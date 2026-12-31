//! Shared HTTP pieces: one client, byte-range parsing, JSON errors.

use std::sync::OnceLock;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// How long a server may say nothing at all, before an answer or in the
/// middle of one. After Wi-Fi goes or the computer sleeps, a dead connection
/// stays quiet for good; given up, it's asked for again from the same place.
/// Long enough for a NAS to start its disks.
pub(crate) const QUIET: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 2 } else { 60 });

/// The same once the first bytes have come: the disks turn, and a connection
/// that stands still now has died on the way. Only for what can be asked for
/// again: a radio station, or a file from the same place on.
pub(crate) const STALLED: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 1 } else { 15 });

/// `body`, ending with an error when nothing comes for `wait` in the middle.
pub(crate) fn lively<S, E>(body: S, wait: std::time::Duration) -> impl futures_util::Stream<Item = std::io::Result<bytes::Bytes>>
where
    S: futures_util::Stream<Item = Result<bytes::Bytes, E>>,
    E: std::error::Error + Send + Sync + 'static,
{
    use futures_util::StreamExt;
    futures_util::stream::unfold(Some((Box::pin(body), false)), move |state| async move {
        let (mut body, begun) = state?;
        let next = if begun { tokio::time::timeout(wait, body.next()).await } else { Ok(body.next().await) };
        match next {
            Ok(Some(Ok(b))) => Some((Ok(b), Some((body, true)))),
            Ok(Some(Err(e))) => Some((Err(std::io::Error::other(e)), None)),
            Ok(None) => None,
            Err(_) => Some((Err(std::io::Error::other("the connection stands still")), None)),
        }
    })
}

fn builder() -> reqwest::ClientBuilder {
    // No overall timeout: streams last as long as the music.
    reqwest::Client::builder()
        .user_agent("Gamp/0.1")
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(QUIET)
        // (It would tell the next server the last one's address, sign-in and all.)
        .referer(false)
}

/// The most a list or a page may weigh: the largest libraries' are some 40 MB.
const MOST: usize = 96 << 20;

/// A whole answer, up to `most` bytes: a server can send without end.
pub async fn read_up_to(mut res: reqwest::Response, most: usize) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(b) = res.chunk().await.map_err(reqwest::Error::without_url)? {
        anyhow::ensure!(out.len() + b.len() <= most, "the answer is too long");
        out.extend_from_slice(&b);
    }
    Ok(out)
}

pub async fn json<T: serde::de::DeserializeOwned>(res: reqwest::Response) -> anyhow::Result<T> {
    Ok(serde_json::from_slice(&read_up_to(res, MOST).await?)?)
}

pub async fn text(res: reqwest::Response) -> anyhow::Result<String> {
    let told = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let coding = told.split_once("charset=").and_then(|(_, c)| encoding_rs::Encoding::for_label(c.trim_matches(['"', ' ']).split(';').next()?.as_bytes()));
    let bytes = read_up_to(res, MOST).await?;
    Ok(coding.unwrap_or(encoding_rs::UTF_8).decode(&bytes).0.into_owned())
}

/// For a person's own servers: what is sent there carries a sign-in, often
/// in headers only that kind of server knows, which would go along wherever
/// the answer points. So only to the same machine (DSM sends 5000 on to
/// 5001), and never from https back to http.
fn stays() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|a| {
        let Some(from) = a.previous().last() else { return a.follow() };
        let host = |u: &url::Url| u.host_str().unwrap_or_default().trim_start_matches("www.").to_ascii_lowercase();
        let (to, https) = (a.url(), a.url().scheme() == "https");
        let same = host(from) == host(to) && (https || from.scheme() == "http");
        if !same {
            let place = to[..url::Position::BeforePath].rsplit('@').next().unwrap_or_default().to_owned();
            return a.error(format!("it sends Gamp on to another address ({place}). If that is yours, use it instead"));
        }
        if a.previous().len() > 10 { a.error("it sends Gamp on in a circle") } else { a.follow() }
    })
}

/// The client for a person's own servers (see `stays`).
pub fn own_client(insecure: bool) -> &'static reqwest::Client {
    static C: OnceLock<[reqwest::Client; 2]> = OnceLock::new();
    &C.get_or_init(|| [false, true].map(|any| builder().redirect(stays()).danger_accept_invalid_certs(any).build().expect("http client")))[insecure as usize]
}

/// Without the characters XML doesn't allow, plain or as a number: one of
/// them in one title would refuse the whole list.
pub(crate) fn clean_xml(xml: &str) -> std::borrow::Cow<'_, str> {
    let good = |c: char| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{fffd}' | '\u{10000}'..);
    let mut out = String::new();
    let mut kept = 0; // up to here `xml` is in `out`
    let mut drop = |from: usize, to: usize, out: &mut String| {
        out.push_str(&xml[kept..from]);
        kept = to;
    };
    let mut changed = false;
    for (i, c) in xml.char_indices() {
        let end = if !good(c) {
            i + c.len_utf8()
        } else if c == '&' && xml[i..].starts_with("&#") {
            let Some(n) = xml.as_bytes()[i + 2..].iter().take(10).position(|b| *b == b';') else { continue };
            let num = &xml[i + 2..i + 2 + n];
            let code = num.strip_prefix('x').map_or_else(|| num.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
            if code.and_then(char::from_u32).is_none_or(good) {
                continue;
            }
            i + 2 + n + 1
        } else {
            continue;
        };
        drop(i, end, &mut out);
        changed = true;
    }
    if !changed {
        return xml.into();
    }
    let len = xml.len();
    drop(len, len, &mut out);
    out.into()
}

pub fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| builder().build().expect("http client"))
}

/// For a server you chose to trust with a self-signed certificate (a NAS
/// on https://192.168.x.x:5001, say).
pub fn insecure_client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| builder().danger_accept_invalid_certs(true).build().expect("http client"))
}

/// For songs: always over a new connection. One kept from before may be dead (the
/// computer slept, the network changed), and the song would count as not playable.
pub fn media_client(insecure: bool) -> &'static reqwest::Client {
    static C: [OnceLock<reqwest::Client>; 2] = [OnceLock::new(), OnceLock::new()];
    C[usize::from(insecure)].get_or_init(|| builder().pool_max_idle_per_host(0).danger_accept_invalid_certs(insecure).build().expect("http client"))
}

/// Whether something from then still holds. By the calendar: `Instant` stands
/// still while a laptop sleeps, and a sign-in or a link doesn't.
pub(crate) fn fresh(at: &std::time::SystemTime, keeps: std::time::Duration) -> bool {
    at.elapsed().is_ok_and(|e| e < keeps)
}

/// For Gamp's own server: a proxy for the web doesn't stand before it.
pub fn local_client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| builder().no_proxy().build().expect("http client"))
}

/// A request's `Range: bytes=…` against a resource of `size` bytes:
/// `Ok(None)` for the whole thing, `Err(())` when unsatisfiable.
pub fn parse_range(header: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(h) = header else { return Ok(None) };
    let Some(spec) = h.strip_prefix("bytes=") else { return Ok(None) };
    let Some((a, b)) = spec.split_once('-') else { return Ok(None) };
    if size == 0 {
        return Err(());
    }
    let (start, end) = match (a.trim(), b.trim()) {
        ("", "") => return Ok(None),
        ("", n) => {
            let n: u64 = n.parse().map_err(|_| ())?;
            (size.saturating_sub(n), size - 1)
        }
        (s, "") => (s.parse().map_err(|_| ())?, size - 1),
        (s, e) => (s.parse().map_err(|_| ())?, e.parse::<u64>().map_err(|_| ())?.min(size - 1)),
    };
    if start > end || start >= size { Err(()) } else { Ok(Some((start, end))) }
}

#[derive(Debug)]
pub struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, axum::Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl<E: std::fmt::Display> From<E> for ApiError {
    fn from(e: E) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

pub fn err(status: StatusCode, msg: impl Into<String>) -> ApiError {
    ApiError(status, msg.into())
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    /// A server that goes quiet (Wi-Fi gone, the computer slept) fails the read, so it's asked again.
    #[tokio::test]
    async fn a_connection_gone_quiet_is_given_up() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", l.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let _ = s.read(&mut [0; 2048]).await;
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc").await.unwrap();
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        });
        let body = async { super::client().get(url).send().await.unwrap().bytes().await };
        let got = tokio::time::timeout(std::time::Duration::from_secs(10), body).await.expect("still waiting");
        assert!(got.unwrap_err().is_timeout());
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range(None, 100), Ok(None));
        assert_eq!(parse_range(Some("bytes=0-9"), 100), Ok(Some((0, 9))));
        assert_eq!(parse_range(Some("bytes=90-"), 100), Ok(Some((90, 99))));
        assert_eq!(parse_range(Some("bytes=-10"), 100), Ok(Some((90, 99))));
        assert_eq!(parse_range(Some("bytes=50-500"), 100), Ok(Some((50, 99))));
        assert_eq!(parse_range(Some("bytes=100-"), 100), Err(()));
    }
}
