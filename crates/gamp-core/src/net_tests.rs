//! Servers as they really are: broken, slow, sending on to others, and more than one address.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::sources::*;
use crate::{store, vault};

fn init() {
    store::init(std::env::temp_dir().join(format!("gamp-core-links-{}", std::process::id())), None);
}

type Seen = Arc<Mutex<Vec<String>>>;

/// A server: `answer` gets the whole request, gives the raw reply.
async fn server(answer: impl Fn(&str) -> Vec<u8> + Send + Sync + 'static) -> (String, Seen) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let seen: Seen = Default::default();
    let (s2, answer) = (seen.clone(), Arc::new(answer));
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let (seen, answer) = (s2.clone(), answer.clone());
            tokio::spawn(async move {
                let mut got = Vec::new();
                let mut b = [0; 8192];
                loop {
                    let n = s.read(&mut b).await.unwrap_or(0);
                    got.extend_from_slice(&b[..n]);
                    let t = String::from_utf8_lossy(&got).into_owned();
                    let Some((head, body)) = t.split_once("\r\n\r\n") else { if n == 0 { return } else { continue } };
                    let want = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").and_then(|v| v.parse::<usize>().ok())).unwrap_or(0);
                    if body.len() >= want || n == 0 { break }
                }
                let t = String::from_utf8_lossy(&got).into_owned();
                seen.lock().unwrap().push(t.clone());
                let _ = s.write_all(&answer(&t)).await;
            });
        }
    });
    (url, seen)
}

fn ok(kind: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
}

fn to(url: &str) -> Vec<u8> {
    format!("HTTP/1.1 302 Found\r\nLocation: {url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes()
}

#[tokio::test]
async fn a_redirect_does_not_take_the_token_along() {
    init();
    let mut leaks = Vec::new();
    for kind in ["plex", "jellyfin", "subsonic"] {
        let (other, seen) = server(|_| ok("audio/mpeg", "abc")).await;
        let (home, _) = server(move |_| to(&format!("{other}/cdn/song.mp3"))).await;
        let acc = Account { id: kind.into(), url: home, username: "ann".into(), password: "pw".into(), token: "TOKEN-SECRET".into(), ..Default::default() };
        let up = match kind { "plex" => plex::media(&acc, "/library/parts/1/file.mp3"), "jellyfin" => jellyfin::media(&acc, "1"), _ => subsonic::media(&acc, "1") };
        assert!(proxy("x", up, &HeaderMap::new()).await.is_ok());
        let got = seen.lock().unwrap().join("\n");
                if got.contains("TOKEN-SECRET") || got.contains("&t=") { leaks.push(kind) }
    }
    assert!(leaks.is_empty(), "sign-in sent to another host by: {leaks:?}");
}

/// Away from home nothing answers at the first address; the second is not known to be the NAS.
#[tokio::test]
/// Run alone with HTTPS_PROXY=http://127.0.0.1:38471 : nothing leaves this computer.
#[tokio::test]
#[ignore]
/// Sends for as long as it is read, up to 256 MB.
async fn endless(head: &'static str) -> (String, Arc<Mutex<u64>>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let sent = Arc::new(Mutex::new(0u64));
    let n = sent.clone();
    tokio::spawn(async move { loop {
        let (mut s, _) = l.accept().await.unwrap();
        let n = n.clone();
        tokio::spawn(async move {
            let _ = s.read(&mut [0; 4096]).await;
            let _ = s.write_all(head.as_bytes()).await;
            let piece = vec![b' '; 1 << 20];
            while *n.lock().unwrap() < 256 << 20 && s.write_all(&piece).await.is_ok() { *n.lock().unwrap() += 1 << 20; }
        });
    }});
    (url, sent)
}

#[tokio::test]
async fn an_endless_answer_is_given_up() {
    init();
    let mut bad = Vec::new();
    let (url, sent) = endless("HTTP/1.1 200 OK\r\nContent-Type: audio/x-mpegurl\r\nConnection: close\r\n\r\n").await;
    let _ = radio::search(&format!("{url}/live.m3u")).await;
    bad.push(("radio .m3u", *sent.lock().unwrap() >> 20));
    let (url, sent) = endless("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n").await;
    let _ = subsonic::browse(&Account { url, ..Default::default() }, "starred").await;
    bad.push(("subsonic", *sent.lock().unwrap() >> 20));
    let (url, sent) = endless("HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nConnection: close\r\n\r\n").await;
    let _ = dlna::browse(&Account { url, ..Default::default() }, "c:0").await;
    bad.push(("dlna", *sent.lock().unwrap() >> 20));
    let (url, sent) = endless("HTTP/1.1 207 Multi-Status\r\nContent-Type: text/xml\r\nConnection: close\r\n\r\n").await;
    let _ = webdav::browse(&Account { url, ..Default::default() }, "files").await;
    bad.push(("webdav", *sent.lock().unwrap() >> 20));
    assert!(bad.iter().all(|b| b.1 < 128), "MB read into memory (the test server stops at 256): {bad:?}");
}

#[test]
fn a_small_feed_stays_small_in_memory() {
    let entity = "x".repeat(100_000);
    let refs = "&a;".repeat(3_000);
    let xml = format!("<!DOCTYPE rss [<!ENTITY a \"{entity}\">]><rss><channel><title>{refs}</title></channel></rss>");
    let f = podcasts::parse_feed(&xml);
    let n = f.map(|f| f.title.len()).unwrap_or(0);
    assert!(n < 20 * xml.len(), "a feed of {} KB became {} MB", xml.len() / 1000, n / 1_000_000);
}

/// Behind a proxy a server often names itself differently (http for https, another name or port).
#[tokio::test]
async fn webdav_full_addresses_under_another_name_play() {
    let xml = |host: &str| format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>{host}/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response><d:response><d:href>{host}/dav/Sub/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response><d:response><d:href>{host}/dav/Song.mp3</d:href></d:response></d:multistatus>"#);
    let (url, _) = server(move |_| { let b = xml("http://cloud.example.com"); format!("HTTP/1.1 207 Multi-Status\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len()).into_bytes() }).await;
    let acc = Account { kind: Kind::Webdav, url: format!("{url}/dav"), username: "ann".into(), password: "pw".into(), ..Default::default() };
    let l = webdav::browse(&acc, "files").await.ok().unwrap();
    let rows: Vec<_> = l.items.iter().map(|i| (i.kind.clone(), i.title.clone(), i.id.clone())).collect();
    let song = l.items.iter().find(|i| i.kind == "track").unwrap();
    let asks = webdav::media(&acc, &song.id).url;
    assert_eq!((asks, rows.len()), (format!("{url}/dav/Song.mp3"), 2));
}

/// UPnP: TotalMatches 0 with items means "not known".
#[tokio::test]
async fn dlna_lists_everything_when_the_total_is_unknown() {
    let (url, _) = server(|req| {
        let start: usize = req.split("<StartingIndex>").nth(1).and_then(|r| r.split('<').next()?.parse().ok()).unwrap();
        let n = 1200usize.saturating_sub(start).min(500);
        let didl: String = (start..start + n).map(|i| format!(r#"&lt;container id="{i}"&gt;&lt;title&gt;A{i}&lt;/title&gt;&lt;/container&gt;"#)).collect();
        ok("text/xml", &format!("<e><Result>&lt;DIDL-Lite&gt;{didl}&lt;/DIDL-Lite&gt;</Result><NumberReturned>{n}</NumberReturned><TotalMatches>0</TotalMatches></e>"))
    }).await;
    let l = dlna::browse(&Account { url, ..Default::default() }, "c:0").await.ok().unwrap();
    assert_eq!(l.items.len(), 1200);
}

/// http://ann:hunter2@nas : how a server behind a proxy's own password is reached.
#[tokio::test]
async fn a_password_in_the_address_is_kept_like_one() {
    init();
    let _one = vault::store::ONE.lock().await;
    vault::store::restart(true);
    let (url, _) = server(|_| ok("application/json", r#"{"subsonic-response":{"status":"ok"}}"#)).await;
    let new = NewAccount { kind: Kind::Subsonic, name: String::new(), url: url.replace("http://", "http://ann:hunter2@"), username: "ann".into(), password: "sealed-one".into(), otp: String::new(), insecure: false };
    let shown = add(new).await.ok().unwrap();
    let file = std::fs::read_to_string(store::data_dir().join("accounts.json")).unwrap();
    let _ = remove_account(shown["id"].as_str().unwrap()).await;
    let mut acc = Account { kind: Kind::Synology, name: "nas".into(), url: "http://ann:hunter2@127.0.0.1:9".into(), username: "ann".into(), ..Default::default() };
    let said = synology::connect(&mut acc, "").await.err().unwrap().1;
    assert!(!file.contains("sealed-one"));
    let where_: Vec<&str> = [("accounts.json", file.contains("hunter2")), ("GET /api/sources", shown.to_string().contains("hunter2")), ("error message", said.contains("hunter2"))].into_iter().filter(|x| x.1).map(|x| x.0).collect();
    assert!(where_.is_empty(), "readable in: {where_:?}; said: {said}");
}

fn tagged() -> Vec<u8> {
    let mut f = b"TIT2".to_vec();
    f.extend([0, 0, 0, 5, 0, 0, 3]);
    f.extend(b"Real");
    let mut v = b"ID3\x03\x00\x00\x00\x00\x00".to_vec();
    v.push(f.len() as u8);
    v.extend(f);
    v.extend(vec![0; 2000]);
    v
}

/// One hiccup while a folder is listed: the next look reads the tags.
#[tokio::test]
async fn tags_missed_once_are_read_later() {
    let down = Arc::new(Mutex::new(true));
    let d = down.clone();
    let (url, _) = server(move |_| {
        if *d.lock().unwrap() { return b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec() }
        let t = tagged();
        let mut r = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", t.len()).into_bytes();
        r.extend(t);
        r
    }).await;
    let look = |sid: &'static str| { let url = url.clone(); async move {
        let mut items = vec![Item::track("/a.mp3", "a")];
        tags::enrich(sid, &mut items, |id| { let url = url.clone(); async move { Some(Upstream::get(format!("{url}{id}"))) } }).await;
        items[0].title.clone()
    }};
    look("hiccup").await;
    *down.lock().unwrap() = false;
    assert_eq!(look("control").await, "Real", "control");
    assert_eq!(look("hiccup").await, "Real");
}

/// A server that takes connections and says nothing.
#[tokio::test]
async fn a_silent_server_does_not_hold_a_folder_for_minutes() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { let mut held = Vec::new(); loop { held.push(l.accept().await); } });
    let mut items: Vec<Item> = (0..18).map(|i| Item::track(format!("/{i}.mp3"), "a")).collect();
    let t = Instant::now();
    tags::enrich("silent", &mut items, |id| { let url = url.clone(); async move { Some(Upstream::get(format!("{url}{id}"))) } }).await;
    let took = t.elapsed();
    // In tests a silent server is given up after 2 s; for real after 8 (tags.rs).
    assert!(took < Duration::from_secs(4), "18 songs: {took:.0?}, 6 at a time; 400 songs, 8 s each for real: {} s", 400u32.div_ceil(6) * 8);
}

/// The file says how long it is; the tag reader must not walk through all of that.
#[test]
/// The same, one at a time and small enough to end: time grows with the claimed length.
#[tokio::test]
#[ignore]
/// Another user of this computer (any program, no browser).
#[tokio::test]
/// Paid podcasts have the subscriber's key in the feed's address.
#[cfg(unix)]
#[tokio::test]
async fn private_feed_addresses_are_only_yours_to_read() {
    use std::os::unix::fs::PermissionsExt;
    init();
    podcasts::action("subscribe", vec![Item::folder("feed:https://example.com/rss?auth=SECRET", "Paid")]).await.ok().unwrap();
    let f = store::data_dir().join("podcasts.json");
    let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
    assert!(std::fs::read_to_string(&f).unwrap().contains("SECRET"));
    let _ = std::fs::remove_file(&f);
    assert_eq!(mode & 0o077, 0, "podcasts.json is {mode:o}");
}

/// A Plex song in the playlist, at the server's other address now (home or away).
#[tokio::test]
async fn a_plex_song_plays_from_the_address_that_works() {
    init();
    let _one = vault::store::ONE.lock().await;
    vault::store::restart(true);
    let (now, _) = server(|_| ok("audio/mpeg", "abc")).await;
    let acc = Account { id: "plex-moved".into(), kind: Kind::Plex, name: "Home".into(), url: "http://127.0.0.1:9".into(), alt_urls: vec!["http://127.0.0.1:9".into(), now], token: "t".into(), ..Default::default() };
    save_account(acc).await.ok().unwrap();
    let id = "/library/parts/1/file.mp3";
    let r = media("plex-moved", id, &sign("plex-moved", id), &HeaderMap::new()).await;
    let _ = remove_account("plex-moved").await;
    assert!(r.is_ok(), "{}", r.err().unwrap().1);
}

/// The password store doesn't answer while a server is added.
#[tokio::test]
/// An ordinary MP3 with a 500 KB cover (title first, then the picture), then with a small one.
#[tokio::test]
async fn songs_with_big_covers_have_their_title() {
    let mut got = Vec::new();
    for cover in [20_000usize, 500_000] {
        let mut v = b"ID3\x03\x00\x00".to_vec();
        let n = (15 + 10 + 14 + cover) as u32;
        v.extend([(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127]);
        v.extend(b"TIT2\x00\x00\x00\x05\x00\x00\x03Real");
        v.extend(b"APIC");
        v.extend((14 + cover as u32).to_be_bytes());
        v.extend(b"\x00\x00\x00image/jpeg\x00\x03\x00\xff");
        v.truncate(v.len() - 1);
        v.extend(vec![0x55; cover]);
        // 200 frames of silence, 128 kbps at 44.1 kHz.
        for _ in 0..200 { v.extend([0xff, 0xfb, 0x90, 0x00]); v.extend([0; 413]); }
        let file = Arc::new(v);
        // The control: the whole file read as a local one.
        let p = std::env::temp_dir().join(format!("gamp-cover-{}-{cover}.mp3", std::process::id()));
        std::fs::write(&p, &file[..]).unwrap();
        use lofty::prelude::*;
        let local = crate::library::read_tags(&p).ok().and_then(|f| f.primary_tag().and_then(|t| t.title().map(|t| t.into_owned())));
        let _ = std::fs::remove_file(&p);
        let (url, _) = server(move |_| {
            let part = &file[..file.len().min(131072)];
            let mut r = format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", part.len() - 1, file.len(), part.len()).into_bytes();
            r.extend(part);
            r
        }).await;
        let mut items = vec![Item::track(format!("/{cover}.mp3"), "file name")];
        tags::enrich("covers", &mut items, |id| { let url = url.clone(); async move { Some(Upstream::get(format!("{url}{id}"))) } }).await;
        got.push((cover, local, items[0].title.clone()));
    }
    assert!(got.iter().all(|g| g.2 == "Real"), "(cover bytes, title as a local file, title over WebDAV): {got:?}");
}
