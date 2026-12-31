//! Reading a track over HTTP for the audio engine: the local server
//! fronts every remote source (with byte ranges), so seeking becomes a
//! new ranged request.

use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use symphonia::core::io::MediaSource;

/// How far ahead of the decoder a track is read, so a slow moment on the
/// network (a SoundCloud fragment, Wi-Fi) is never heard as a skip.
const AHEAD: u64 = 8 << 20;
/// What is kept behind the decoder (the decoder steps back a little).
const BEHIND: usize = 1 << 20;
/// A seek forward this short waits for the read-ahead instead of reconnecting.
const HOP: u64 = 256 << 10;
/// How long a lost connection is tried again once the music in hand has run out.
const PATIENCE: Duration = Duration::from_secs(60);

/// The read-ahead: bytes `base..base + data.len()` of the track.
#[derive(Default)]
struct Buf {
    base: u64,
    data: Vec<u8>,
    pos: u64,
    /// Bumped by a far seek: the reader for the old place stops.
    generation: u64,
    done: bool,
    error: Option<String>,
    closed: bool,
}

type Shared = Arc<(Mutex<Buf>, Condvar)>;

pub struct HttpSource {
    shared: Shared,
    client: reqwest::blocking::Client,
    url: String,
    len: Option<u64>,
    seekable: bool,
    /// A radio station: it never ends by itself (`X-Gamp-Station`).
    station: bool,
    mime: Option<String>,
    /// Where in the track this file begins (`X-Gamp-Start`; 0 normally).
    start: f64,
}

fn client() -> reqwest::blocking::Client {
    // No overall timeout: a stream lasts as long as the music.
    reqwest::blocking::Client::builder().no_proxy().connect_timeout(Duration::from_secs(15)).timeout(None).build().expect("http client")
}

impl HttpSource {
    /// Opens `url`, learning its length and whether it can seek.
    pub fn open(url: &str) -> anyhow::Result<HttpSource> {
        let client = client();
        let resp = client.get(url).header("Range", "bytes=0-").send()?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().unwrap_or_default();
            let why = serde_error(&body).unwrap_or_else(|| status.to_string());
            anyhow::bail!("{why}");
        }
        let h = resp.headers();
        let total = h
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next()?.parse::<u64>().ok())
            .or_else(|| h.get("content-length").and_then(|v| v.to_str().ok()?.parse().ok()));
        let ranges = status == reqwest::StatusCode::PARTIAL_CONTENT || h.get("accept-ranges").is_some_and(|v| v.as_bytes() == b"bytes");
        let mime = h.get("content-type").and_then(|v| v.to_str().ok()).map(|m| m.split(';').next().unwrap_or("").trim().to_lowercase());
        let start = h.get("x-gamp-start").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(0.0);
        let station = total.is_none() && h.contains_key("x-gamp-station");
        let src = HttpSource { shared: Arc::default(), client, url: url.to_owned(), len: total, seekable: ranges && total.is_some(), station, mime, start };
        src.fetch(0, Some(resp));
        Ok(src)
    }

    /// Reads the track into the buffer from where it ends, on a thread of its own.
    fn fetch(&self, generation: u64, resp: Option<reqwest::blocking::Response>) {
        let (shared, client, url, len, seekable, station) = (self.shared.clone(), self.client.clone(), self.url.clone(), self.len, self.seekable, self.station);
        let _ = std::thread::Builder::new().name("gamp-read-ahead".into()).spawn(move || fetch(shared, client, url, len, seekable, station, generation, resp));
    }

    pub fn start(&self) -> f64 {
        self.start
    }

    /// The format the server says it sent, when that's specific.
    pub fn ext(&self) -> Option<String> {
        let e = match self.mime.as_deref()? {
            "audio/mp4" | "audio/m4a" | "audio/x-m4a" | "audio/aac" => "m4a",
            "audio/flac" | "audio/x-flac" => "flac",
            "audio/ogg" => "ogg",
            "audio/opus" => "opus",
            "audio/webm" => "webm",
            "audio/x-wavpack" | "audio/wavpack" => "wv",
            _ => return None,
        };
        Some(e.to_owned())
    }
}

impl Drop for HttpSource {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap().closed = true;
        self.shared.1.notify_all();
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch(shared: Shared, client: reqwest::blocking::Client, url: String, len: Option<u64>, seekable: bool, station: bool, generation: u64, mut resp: Option<reqwest::blocking::Response>) {
    let (lock, cv) = &*shared;
    let mut chunk = vec![0u8; 64 << 10];
    loop {
        // Wait while far enough ahead.
        let at = {
            let mut b = lock.lock().unwrap();
            loop {
                if b.closed || b.generation != generation {
                    return;
                }
                let end = b.base + b.data.len() as u64;
                if end.saturating_sub(b.pos) < AHEAD {
                    break end;
                }
                b = cv.wait(b).unwrap();
            }
        };
        // A connection that drops before the end (Wi-Fi, an expired link
        // upstream, the computer asleep) picks up where it was. There are often
        // minutes of music in hand: it's given up only when those have run
        // out and nothing came for `PATIENCE` after.
        // A station goes on with what it plays now.
        let short = station || seekable && len.is_some_and(|l| at < l);
        let (mut got, mut tries, mut dry) = (Ok(0), 0u64, None::<Instant>);
        loop {
            if tries > 0 {
                std::thread::sleep(Duration::from_millis(500 * tries.min(10)));
                let b = lock.lock().unwrap();
                if b.closed || b.generation != generation {
                    return;
                }
                if b.pos < at {
                    dry = None;
                } else if dry.get_or_insert_with(Instant::now).elapsed() > PATIENCE {
                    break;
                }
            }
            tries += 1;
            if resp.is_none() {
                let from = if station { 0 } else { at };
                match client.get(&url).header("Range", format!("bytes={from}-")).send() {
                    Ok(mut r) if r.status().is_success() => {
                        // The whole file, not the part: the way there is read and dropped.
                        let mut left = if r.status() == reqwest::StatusCode::PARTIAL_CONTENT { 0 } else { from };
                        while left > 0 {
                            let n = chunk.len().min(left as usize);
                            match r.read(&mut chunk[..n]) {
                                Ok(n) if n > 0 => left -= n as u64,
                                _ => break,
                            }
                            let b = lock.lock().unwrap();
                            if b.closed || b.generation != generation {
                                return;
                            }
                        }
                        if left > 0 {
                            got = Err("the connection ended early".into());
                            continue;
                        }
                        resp = Some(r);
                    }
                    Ok(r) => {
                        got = Err(r.status().to_string());
                        if r.status().is_client_error() {
                            break; // gone for good
                        }
                        continue;
                    }
                    Err(e) => {
                        got = Err(e.to_string());
                        continue;
                    }
                }
            }
            match resp.as_mut().unwrap().read(&mut chunk) {
                Ok(0) if short => {
                    got = Err("the connection ended early".into());
                    resp = None;
                }
                Ok(n) => {
                    got = Ok(n);
                    break;
                }
                Err(e) => {
                    got = Err(e.to_string());
                    resp = None;
                    if !short {
                        break;
                    }
                }
            }
        }
        let mut b = lock.lock().unwrap();
        if b.closed || b.generation != generation {
            return;
        }
        match got {
            Ok(0) => b.done = true,
            Ok(n) => {
                b.data.extend_from_slice(&chunk[..n]);
                // Let go of what the decoder is well past.
                let behind = (b.pos - b.base) as usize;
                if behind > 2 * BEHIND {
                    let drop = behind - BEHIND;
                    b.data.drain(..drop);
                    b.base += drop as u64;
                }
            }
            Err(e) => b.error = Some(e),
        }
        let stop = b.done || b.error.is_some();
        drop(b);
        cv.notify_all();
        if stop {
            return;
        }
    }
}

/// `{"error": "..."}` from the local server.
fn serde_error(body: &str) -> Option<String> {
    let i = body.find("\"error\":\"")? + 9;
    let rest = &body[i..];
    Some(rest[..rest.find('"')?].to_owned())
}

impl Read for HttpSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let (lock, cv) = &*self.shared;
        let mut b = lock.lock().unwrap();
        loop {
            let end = b.base + b.data.len() as u64;
            if b.pos < end {
                let from = (b.pos - b.base) as usize;
                let n = buf.len().min(b.data.len() - from);
                buf[..n].copy_from_slice(&b.data[from..from + n]);
                b.pos += n as u64;
                drop(b);
                cv.notify_all();
                return Ok(n);
            }
            if b.done {
                return Ok(0);
            }
            if let Some(e) = &b.error {
                return Err(std::io::Error::other(e.clone()));
            }
            b = cv.wait(b).unwrap();
        }
    }
}

impl Seek for HttpSource {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let (lock, cv) = &*self.shared;
        let mut b = lock.lock().unwrap();
        let target = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::Current(d) => b.pos as i64 + d,
            SeekFrom::End(d) => self.len.ok_or_else(|| std::io::Error::other("unknown length"))? as i64 + d,
        };
        if target < 0 {
            return Err(std::io::Error::other("seek before start"));
        }
        let target = target as u64;
        let end = b.base + b.data.len() as u64;
        log::debug!("at {} seek to {target} ({:+})", b.pos, target as i64 - b.pos as i64);
        if target >= b.base && (target <= end + HOP || b.done) {
            // In the buffer, or a short hop the read-ahead is about to cover.
            b.pos = target;
        } else {
            // Somewhere else: a new request from there.
            b.generation += 1;
            let generation = b.generation;
            (b.base, b.pos, b.done, b.error) = (target, target, false, None);
            b.data.clear();
            drop(b);
            self.fetch(generation, None);
        }
        cv.notify_all();
        Ok(target)
    }
}

impl MediaSource for HttpSource {
    fn is_seekable(&self) -> bool {
        self.seekable
    }
    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

/// The file type a URL points at, for the decoder's hint.
pub fn ext_of(url: &str) -> Option<String> {
    if let Some(i) = url.find("f=.") {
        let rest = &url[i + 3..];
        return Some(rest.split(['&', '#']).next().unwrap_or("").to_lowercase());
    }
    let path = url.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    last.rsplit_once('.').map(|(_, e)| e.to_lowercase()).filter(|e| e.len() <= 4)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    #[test]
    fn a_dropped_connection_picks_up_where_it_was() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/song.mp3", listener.local_addr().unwrap());
        let body = data.clone();
        std::thread::spawn(move || {
            for (n, conn) in listener.incoming().enumerate() {
                let mut c = conn.unwrap();
                let mut req = [0u8; 2048];
                let got = c.read(&mut req).unwrap();
                let req = String::from_utf8_lossy(&req[..got]).to_string();
                let from: usize = req.split("bytes=").nth(1).and_then(|r| r.split('-').next()?.parse().ok()).unwrap_or(0);
                let head = format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n", body.len() - from, body.len() - 1, body.len());
                c.write_all(head.as_bytes()).unwrap();
                // The first answer hangs up a third of the way through.
                let end = if n == 0 { body.len() / 3 } else { body.len() };
                let _ = c.write_all(&body[from..end]);
            }
        });
        let mut src = super::HttpSource::open(&url).unwrap();
        let mut all = Vec::new();
        src.read_to_end(&mut all).unwrap();
        assert!(all == data, "read {} of {} bytes", all.len(), data.len());
    }

    /// The internet gone for a moment: the local server answers with an error
    /// meanwhile, and the song goes on after, instead of ending early.
    #[test]
    fn a_short_outage_does_not_end_the_song() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/song.mp3", listener.local_addr().unwrap());
        let body = data.clone();
        std::thread::spawn(move || {
            for (n, conn) in listener.incoming().enumerate() {
                let mut c = conn.unwrap();
                let mut req = [0u8; 2048];
                let got = c.read(&mut req).unwrap();
                if n == 1 || n == 2 {
                    let _ = c.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let req = String::from_utf8_lossy(&req[..got]).to_string();
                let from: usize = req.split("bytes=").nth(1).and_then(|r| r.split('-').next()?.parse().ok()).unwrap_or(0);
                let head = format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\nConnection: close\r\n\r\n", body.len() - from, body.len() - 1, body.len());
                c.write_all(head.as_bytes()).unwrap();
                let end = if n == 0 { body.len() / 3 } else { body.len() };
                let _ = c.write_all(&body[from..end]);
            }
        });
        let mut src = super::HttpSource::open(&url).unwrap();
        let mut all = Vec::new();
        src.read_to_end(&mut all).unwrap();
        assert!(all == data, "read {} of {} bytes", all.len(), data.len());
    }

    /// A station that drops for a moment is connected again; a file someone
    /// linked to, that only looks like one, isn't played over and over.
    #[test]
    fn a_station_that_drops_is_connected_again() {
        for station in [true, false] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/radio", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                for (n, conn) in listener.incoming().enumerate() {
                    let mut c = conn.unwrap();
                    let _ = c.read(&mut [0u8; 2048]).unwrap();
                    if n == 1 {
                        let _ = c.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        continue;
                    }
                    let mark = if station { "X-Gamp-Station: 1\r\n" } else { "" };
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\n{mark}Connection: close\r\n\r\n").as_bytes());
                    let _ = c.write_all(&[n as u8; 1000]);
                }
            });
            let mut src = super::HttpSource::open(&url).unwrap();
            let mut buf = vec![9u8; 2000];
            if station {
                src.read_exact(&mut buf).unwrap();
                assert!(buf[..1000] == [0; 1000] && buf[1000..] == [2; 1000]);
            } else {
                assert_eq!(src.read_to_end(&mut Vec::new()).unwrap(), 1000);
            }
        }
    }

    /// Reading ahead keeps every byte in place across near and far seeks.
    #[test]
    fn seeks_read_the_right_bytes() {
        use std::io::{Seek, SeekFrom};
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/song.mp3", listener.local_addr().unwrap());
        let body = data.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let body = body.clone();
                std::thread::spawn(move || {
                    let mut c = conn.unwrap();
                    let mut req = [0u8; 2048];
                    let got = c.read(&mut req).unwrap();
                    let req = String::from_utf8_lossy(&req[..got]).to_string();
                    let from: usize = req.split("bytes=").nth(1).and_then(|r| r.split('-').next()?.parse().ok()).unwrap_or(0);
                    let head = format!("HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n", body.len() - from, body.len() - 1, body.len());
                    let _ = c.write_all(head.as_bytes());
                    let _ = c.write_all(&body[from..]);
                });
            }
        });
        let mut src = super::HttpSource::open(&url).unwrap();
        let mut buf = vec![0u8; 5000];
        for at in [0u64, 100, 4000, 2_900_000, 10, 1_500_000, 1_500_100] {
            src.seek(SeekFrom::Start(at)).unwrap();
            src.read_exact(&mut buf).unwrap();
            assert!(buf[..] == data[at as usize..at as usize + 5000], "at {at}");
        }
        src.seek(SeekFrom::Start(2_999_000)).unwrap();
        let mut rest = Vec::new();
        src.read_to_end(&mut rest).unwrap();
        assert_eq!(rest.len(), 1000);
    }

    #[test]
    fn extensions() {
        assert_eq!(super::ext_of("/media/spotify/abc.wav").as_deref(), Some("wav"));
        assert_eq!(super::ext_of("/media/remote/x/y?s=1&f=.flac").as_deref(), Some("flac"));
        assert_eq!(super::ext_of("/media/local/8f9e").as_deref(), None);
    }
}

#[cfg(test)]
mod whole_file_tests {
    use super::*;
    use std::io::Write;

    /// A server that says it does ranges and then sends the whole file.
    #[test]
    fn a_whole_file_sent_for_a_part_is_not_taken_for_the_part() {
        let data: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/song.mp3", l.local_addr().unwrap());
        let body = data.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let body = body.clone();
                std::thread::spawn(move || {
                    let mut c = c.unwrap();
                    let _ = c.read(&mut [0u8; 2048]);
                    let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                    let _ = c.write_all(&body);
                });
            }
        });
        let mut src = HttpSource::open(&url).unwrap();
        let mut b = [0u8; 100];
        src.read_exact(&mut b).unwrap();
        src.seek(SeekFrom::Start(2_900_000)).unwrap();
        match src.read_exact(&mut b) {
            Ok(()) => assert!(b[..] == data[2_900_000..2_900_100], "after a seek to 2900000 came the bytes of place 0: {}", b[..] == data[..100]),
            Err(e) => println!("an error is fine: {e}"),
        }
    }
}
