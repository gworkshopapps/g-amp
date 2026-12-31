//! A second look at the fixes of December 30, 2026: what they missed or broke.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::review_tests::{init, ok, on, server};
use crate::sources::*;
use crate::vault;

/// The check for a feed's own entities looks before the cleaning, which then puts the word together.
#[test]
fn a_feed_cannot_smuggle_in_entities() {
    let feed = |word: &str| format!(r#"<!DOCTYPE rss [<!{word} a "{}">]><rss><channel><title>Show</title><item><title>{}</title><enclosure url="http://x/1.mp3" type="audio/mpeg"/></item></channel></rss>"#, "x".repeat(50_000), "&a;".repeat(200));
    assert!(podcasts::parse_feed(&feed("ENTITY")).is_err(), "control: refused");
    let odd = feed("ENT\u{1}ITY");
    let r = podcasts::parse_feed(&odd).map(|f| f.episodes[0].title.len());
    assert!(r.is_err(), "taken: {} bytes of feed became a title of {:?} bytes", odd.len(), r);
}

/// Emoji as two halves (&#55357;&#56832;), as some servers write them. A probe.
#[test]
fn probe_half_characters() {
    let r = podcasts::parse_feed("<rss><channel><title>S</title><item><title>T&#55357;&#56832;</title><enclosure url=\"http://x/1.mp3\" type=\"audio/mpeg\"/></item></channel></rss>").map(|f| f.episodes.len());
    assert!(r.is_ok(), "{r:?}");
}

/// The server's own description goes through the same XML reader.
#[test]
fn an_odd_character_in_a_server_name() {
    let d = |n: &str| format!(r#"<root><device><friendlyName>{n}</friendlyName><UDN>uuid:1</UDN><serviceList><service><serviceType>urn:schemas-upnp-org:service:ContentDirectory:1</serviceType><controlURL>/c</controlURL></service></serviceList></device></root>"#);
    assert!(dlna::parse_description(&d("Ann's music"), "http://x/d.xml").is_some(), "control");
    assert!(dlna::parse_description(&d("Ann\u{1}s music"), "http://x/d.xml").is_some(), "the server is not found at all");
}

/// 500 good songs, then a page with something unreadable.
#[tokio::test]
async fn a_bad_second_page_keeps_the_first() {
    let (url, _) = server(Duration::ZERO, |req| {
        let first = req.contains("<StartingIndex>0<");
        let item = |i: usize, t: &str| format!(r#"<item id="{i}"><dc:title>{t}</dc:title><upnp:class>object.item.audioItem</upnp:class><res protocolInfo="http-get:*:audio/mpeg:*">http://x/{i}.mp3</res></item>"#);
        let items: String = if first { (0..500).map(|i| item(i, "Song")).collect() } else { item(500, "Rock & Roll") };
        let didl = format!(r#"<DIDL-Lite xmlns="a" xmlns:dc="b" xmlns:upnp="c">{items}</DIDL-Lite>"#).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        ok(&format!("<e><Result>{didl}</Result><NumberReturned>{}</NumberReturned><TotalMatches>501</TotalMatches></e>", if first { 500 } else { 1 }))
    }).await;
    let acc = Account { id: "dlna-1".into(), kind: Kind::Dlna, name: "NAS".into(), url, ..Default::default() };
    let r = dlna::browse(&acc, "c:0").await;
    let n = r.as_ref().map(|l| l.items.len()).unwrap_or(0);
    assert!(n >= 500, "{n} of 501 songs listed: {}", r.err().map(|e| e.1).unwrap_or_default());
}

/// http://ann@nas/dav, with the password in its box.
#[tokio::test]
async fn webdav_name_in_the_address_password_in_the_box() {
    use base64::Engine;
    init();
    let (url, seen) = server(Duration::ZERO, |_| "HTTP/1.1 401 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()).await;
    let mut acc = Account { kind: Kind::Webdav, name: "nas".into(), url: url.replace("http://", "http://ann@") + "/dav", password: "hunter2".into(), ..Default::default() };
    let _ = webdav::connect(&mut acc).await;
    let asked = seen.lock().unwrap().join("\n");
    let sent = asked.split("Basic ").nth(1).and_then(|s| s.split("\r\n").next()).and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()).map(|b| String::from_utf8_lossy(&b).into_owned());
    assert_eq!(sent.as_deref(), Some("ann:hunter2"), "the password typed in the box is not sent");
}

/// Asked at home, then the laptop sleeps and wakes elsewhere: `Instant` stands still in sleep.
#[tokio::test]
async fn another_network_right_after_the_question() {
    init();
    static AWAY: AtomicBool = AtomicBool::new(false);
    let (url, seen) = server(Duration::ZERO, |_| ok(if AWAY.load(Ordering::SeqCst) { r#"{"MediaContainer":{"machineIdentifier":"SOMEONE-ELSES"}}"# } else { r#"{"MediaContainer":{"machineIdentifier":"MINE-FX1"}}"# })).await;
    let acc = Account { id: "plex-fx1".into(), kind: Kind::Plex, name: "Home".into(), url: url.clone(), alt_urls: vec![url], token: "TOKEN-SECRET".into(), user_id: "MINE-FX1".into(), ..Default::default() };
    assert!(plex::browse(&acc, "playlists").await.is_ok(), "control: at home");
    AWAY.store(true, Ordering::SeqCst);
    seen.lock().unwrap().clear();
    let _ = plex::browse(&acc, "playlists").await;
    assert!(!seen.lock().unwrap().join("\n").contains("TOKEN-SECRET"), "the stranger got the token");
}

/// Signed in anew while a list with the old sign-in still looks for the server.
#[tokio::test]
async fn a_new_sign_in_is_not_overwritten_by_an_old_list() {
    init();
    let _one = vault::store::ONE.lock().await;
    vault::store::restart(true);
    let (slow, _) = server(Duration::from_millis(1200), |_| ok(r#"{"MediaContainer":{"machineIdentifier":"M"}}"#)).await;
    let acc = |t: &str| Account { id: "plex-anew".into(), kind: Kind::Plex, name: "Home".into(), url: "http://127.0.0.1:9".into(), alt_urls: vec!["http://127.0.0.1:9".into(), slow.clone()], token: t.into(), user_id: "M".into(), ..Default::default() };
    save_account(acc("OLD")).await.ok().unwrap();
    let loading = tokio::spawn(browse("plex-anew", "playlists"));
    tokio::time::sleep(Duration::from_millis(400)).await;
    save_account(acc("NEW")).await.ok().unwrap();
    let _ = loading.await;
    let now = accounts().await.into_iter().find(|a| a.id == "plex-anew").map(|a| a.token);
    let _ = remove_account("plex-anew").await;
    assert_eq!(now.as_deref(), Some("NEW"), "the old token is back in accounts.json");
}

/// A NAS (or the proxy before it) that sends on to another name: refused now, but is it said?
#[tokio::test]
async fn a_nas_that_sends_on_says_so() {
    init();
    let (other, _) = server(Duration::ZERO, |_| ok(r#"{"success":true,"data":{}}"#)).await;
    let other = other.replace("127.0.0.1", "localhost");
    let (home, _) = server(Duration::ZERO, move |_| on(301, &format!("{other}/webapi/query.cgi"))).await;
    let mut acc = Account { id: "nas-on".into(), kind: Kind::Synology, name: "nas".into(), url: home, username: "ann".into(), password: "pw".into(), ..Default::default() };
    let said = synology::connect(&mut acc, "").await.err().unwrap().1;
    assert!(said.contains("another address"), "said: {said}");
}

/// The same for a Plex kept with its old address.
#[tokio::test]
async fn a_plex_that_sends_on_says_so() {
    init();
    let (other, _) = server(Duration::ZERO, |_| ok(r#"{"MediaContainer":{"machineIdentifier":"P"}}"#)).await;
    let other = other.replace("127.0.0.1", "localhost");
    let (home, _) = server(Duration::ZERO, move |_| on(301, &format!("{other}/identity"))).await;
    let acc = Account { id: "plex-on".into(), kind: Kind::Plex, name: "Home".into(), url: home.clone(), alt_urls: vec![home], token: "t".into(), user_id: "P".into(), ..Default::default() };
    let said = plex::browse(&acc, "playlists").await.err().unwrap().1;
    assert!(said.contains("another address"), "said: {said}");
}
