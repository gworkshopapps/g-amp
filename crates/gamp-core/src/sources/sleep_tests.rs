//! The first song after the computer slept: the connection kept from
//! before is dead, and the server is there.
use super::*;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

/// Answers every request, but for the second one on its first connection:
/// that one it hangs up on, or (`silent`) says nothing to. What came where.
fn server(silent: bool) -> (String, Arc<Mutex<Vec<(usize, usize)>>>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/song.mp3", l.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<(usize, usize)>>> = Default::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for (n, c) in l.incoming().enumerate() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut c = c.unwrap();
                for k in 0.. {
                    let mut b = [0u8; 4096];
                    if c.read(&mut b).unwrap_or(0) == 0 {
                        return;
                    }
                    log.lock().unwrap().push((n, k));
                    if (n, k) == (0, 1) {
                        if silent {
                            std::thread::sleep(std::time::Duration::from_secs(60));
                        }
                        return;
                    }
                    let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 5\r\n\r\nMUSIC");
                }
            });
        }
    });
    (url, seen)
}

async fn play(url: &str) -> Result<String, String> {
    let r = proxy("The NAS", Upstream::get(url), &HeaderMap::new()).await.map_err(|e| e.1)?;
    let b = axum::body::to_bytes(r.into_body(), 100).await.map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

async fn after_sleep(silent: bool) {
    let (url, seen) = server(silent);
    assert_eq!(play(&url).await.as_deref(), Ok("MUSIC"));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let second = tokio::time::timeout(std::time::Duration::from_secs(30), play(&url)).await.expect("no answer at all");
    let third = play(&url).await;
    let seen = seen.lock().unwrap().clone();
    assert!(second.as_deref() == Ok("MUSIC"), "the song after: {second:?}; the one after that: {third:?}; (connection, request): {seen:?}");
}

#[tokio::test]
async fn the_song_after_sleep_plays_when_the_server_dropped_the_connection() {
    after_sleep(false).await;
}

#[tokio::test]
async fn the_song_after_sleep_plays_when_the_connection_is_silent() {
    after_sleep(true).await;
}
