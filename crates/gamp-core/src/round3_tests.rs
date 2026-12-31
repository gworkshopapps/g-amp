//! From the third round of reading (December 31, 2026).
use std::time::Duration;

/// A radio station whose address ends in .mp3 (as most Icecast mounts do),
/// opened by its address or from an .m3u, against the same one by "radio".
#[tokio::test]
async fn a_station_at_an_mp3_address_is_a_station() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    crate::store::init(std::env::temp_dir().join(format!("gamp-core-links-{}", std::process::id())), None);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/live.mp3", l.local_addr().unwrap());
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = asked.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let mut b = [0; 4096];
            let n = s.read(&mut b).await.unwrap_or(0);
            seen.lock().unwrap().push(String::from_utf8_lossy(&b[..n]).to_lowercase());
            let _ = s.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/mpeg\r\nicy-name: Test FM\r\nicy-br: 128\r\n\r\nabcabcabc").await;
        }
    });
    let none = axum::http::HeaderMap::new();
    let marked = |r: axum::response::Response| r.headers().contains_key("x-gamp-station");
    let ask = |sid: &'static str| {
        let (url, none) = (url.clone(), none.clone());
        async move { tokio::time::timeout(Duration::from_secs(60), crate::sources::media(sid, &url, &crate::sources::sign(sid, &url), &none)).await.expect("no answer").ok().expect("refused") }
    };
    assert!(marked(ask("radio").await), "from the radio list it is one");
    let (link, live) = crate::sources::link_media_url(&url);
    let sid = if link.starts_with("/media/remote/radio/") { "radio" } else { "podcasts" };
    let is = marked(ask(sid).await);
    let titles = asked.lock().unwrap().last().unwrap().contains("icy-metadata");
    assert!(is && titles, "opened by its address: as {sid}, live {live}, connected again when it drops {is}, titles asked for {titles}");
}
