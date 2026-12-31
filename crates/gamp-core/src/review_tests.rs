//! Faults found by reading (December 30, 2026), each by the test that showed it.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::sources::*;
use crate::{store, vault};

pub(crate) type Seen = Arc<Mutex<Vec<String>>>;

pub(crate) fn init() {
    store::init(std::env::temp_dir().join(format!("gamp-core-links-{}", std::process::id())), None);
}

/// A server that answers after `wait`; what it was asked is kept.
pub(crate) async fn server(wait: Duration, answer: impl Fn(&str) -> String + Send + Sync + 'static) -> (String, Seen) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let seen: Seen = Default::default();
    let (s2, answer) = (seen.clone(), Arc::new(answer));
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let (seen, answer) = (s2.clone(), answer.clone());
            tokio::spawn(async move {
                let (mut got, mut b) = (Vec::new(), [0; 8192]);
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
                tokio::time::sleep(wait).await;
                let _ = s.write_all(answer(&t).as_bytes()).await;
            });
        }
    });
    (url, seen)
}

pub(crate) fn ok(body: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

pub(crate) fn on(code: u16, url: &str) -> String {
    format!("HTTP/1.1 {code} Moved\r\nLocation: {url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

/// Opening a list on a server that sends on to another host.
#[tokio::test]
async fn a_list_that_is_redirected_does_not_take_the_token_along() {
    init();
    let mut leaks = Vec::new();
    for kind in ["plex", "jellyfin"] {
        let (other, seen) = server(Duration::ZERO, |_| ok("{}")).await;
        let other = other.replace("127.0.0.1", "localhost"); // another host by name
        let (home, _) = server(Duration::ZERO, move |_| on(302, &format!("{other}/login"))).await;
        let acc = Account { id: kind.into(), url: home, username: "ann".into(), token: "TOKEN-SECRET".into(), user_id: "u".into(), ..Default::default() };
        let _ = if kind == "plex" { plex::browse(&acc, "playlists").await } else { jellyfin::browse(&acc, "playlists").await };
        let got = seen.lock().unwrap().join("\n");
        if got.contains("TOKEN-SECRET") { leaks.push(kind) }
    }
    assert!(leaks.is_empty(), "token sent to another host by: {leaks:?}");
}

/// Adding a Jellyfin server whose address answers 307/308 to another host.
#[tokio::test]
async fn a_redirected_sign_in_does_not_hand_the_password_to_another_host() {
    init();
    let (other, seen) = server(Duration::ZERO, |_| ok("{}")).await;
    let other = other.replace("127.0.0.1", "localhost"); // another host by name
    let (home, _) = server(Duration::ZERO, move |_| on(307, &format!("{other}/x"))).await;
    let mut acc = Account { kind: Kind::Jellyfin, url: home, username: "ann".into(), password: "hunter2".into(), ..Default::default() };
    let _ = jellyfin::connect(&mut acc, false).await;
    let got = seen.lock().unwrap().join("\n");
    assert!(!got.contains("hunter2"), "the other host got: {got}");
}

/// Away from home, 192.168.1.5:32400 is someone else's Plex (or any page that says 200).
#[tokio::test]
async fn a_strange_plex_at_the_home_address_does_not_get_the_token() {
    init();
    let _one = vault::store::ONE.lock().await;
    vault::store::restart(true);
    let (stranger, seen) = server(Duration::ZERO, |_| ok(r#"{"MediaContainer":{"machineIdentifier":"SOMEONE-ELSES"}}"#)).await;
    let (mine, asked) = server(Duration::ZERO, |_| ok(r#"{"MediaContainer":{"machineIdentifier":"MINE"}}"#)).await;
    let acc = Account { id: "plex-away".into(), kind: Kind::Plex, name: "Home".into(), url: "http://127.0.0.1:9".into(), alt_urls: vec![stranger, mine], token: "TOKEN-SECRET".into(), user_id: "MINE".into(), ..Default::default() };
    save_account(acc.clone()).await.ok().unwrap();
    let _ = plex::browse(&acc, "playlists").await;
    let _ = remove_account("plex-away").await;
    let (got, right) = (seen.lock().unwrap().join("\n"), asked.lock().unwrap().join("\n"));
    assert!(!got.contains("TOKEN-SECRET") && right.contains("TOKEN-SECRET"), "stranger got the token: {}; my server was asked: {}", got.contains("TOKEN-SECRET"), !right.is_empty());
}

/// Removed in Settings while a list of it still loads.
#[tokio::test]
async fn a_removed_server_stays_removed() {
    init();
    let _one = vault::store::ONE.lock().await;
    vault::store::restart(true);
    let (slow, _) = server(Duration::from_millis(800), |_| ok("{}")).await;
    let acc = Account { id: "plex-gone".into(), kind: Kind::Plex, name: "Home".into(), url: "http://127.0.0.1:9".into(), alt_urls: vec!["http://127.0.0.1:9".into(), slow], token: "t".into(), ..Default::default() };
    save_account(acc).await.ok().unwrap();
    let loading = tokio::spawn(browse("plex-gone", "playlists"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    remove_account("plex-gone").await.ok().unwrap();
    let _ = loading.await;
    let back = accounts().await.iter().any(|a| a.id == "plex-gone");
    let _ = remove_account("plex-gone").await;
    assert!(!back, "the removed server is in accounts.json again");
}

/// Two NAS; one hangs. The other is signed in already.
#[tokio::test]
async fn a_hanging_nas_does_not_hold_up_the_other() {
    init();
    let nas = |req: &str| ok(if req.contains("query.cgi") {
        r#"{"success":true,"data":{"SYNO.API.Auth":{"path":"auth.cgi","minVersion":1,"maxVersion":7},"SYNO.AudioStation.Song":{"path":"song.cgi","minVersion":1,"maxVersion":3}}}"#
    } else { r#"{"success":true,"data":{"sid":"S1","songs":[]}}"# });
    let (good, _) = server(Duration::ZERO, nas).await;
    let (hangs, _) = server(Duration::from_secs(600), nas).await;
    let acc = |id: &str, url: String| Account { id: id.into(), kind: Kind::Synology, name: id.into(), url, username: "ann".into(), password: "pw".into(), ..Default::default() };
    let good = acc("nas-good", good);
    assert!(synology::browse(&good, "songs").await.is_ok());
    let t = Instant::now();
    assert!(synology::browse(&good, "songs").await.is_ok());
    let alone = t.elapsed();
    let bad = acc("nas-hangs", hangs);
    let stuck = tokio::spawn(async move { synology::browse(&bad, "songs").await.is_ok() });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let t = Instant::now();
    assert!(synology::browse(&good, "songs").await.is_ok());
    let took = t.elapsed();
    assert!(!stuck.await.unwrap());
    // (A silent server is given up after 2 s in tests, 60 for real.)
    assert!(took < Duration::from_secs(1), "the good NAS: {alone:.0?} alone, {took:.1?} while the other hangs");
}

/// A DLNA song in the playlist, before (or without) the server being found again.
#[tokio::test]
async fn a_dlna_song_plays_after_a_restart() {
    init();
    let (url, _) = server(Duration::ZERO, |_| ok("abc")).await;
    let id = format!("{url}/m/1.mp3");
    let r = media("dlna-0badcafe", &id, &sign("dlna-0badcafe", &id), &HeaderMap::new()).await;
    assert!(r.is_ok(), "{}", r.err().unwrap().1);
}

/// One song with a stray control character in its title.
#[test]
fn one_odd_title_does_not_hide_a_dlna_folder() {
    let item = |i: usize, t: &str| format!(r#"<item id="{i}"><dc:title>{t}</dc:title><upnp:class>object.item.audioItem</upnp:class><res protocolInfo="http-get:*:audio/mpeg:*">http://x/{i}.mp3</res></item>"#);
    let didl = |odd: &str| format!(r#"<DIDL-Lite xmlns="a" xmlns:dc="b" xmlns:upnp="c">{}{}{}</DIDL-Lite>"#, item(1, "One"), item(2, odd), item(3, "Three"));
    assert_eq!(dlna::parse_didl(&didl("Two")).unwrap().len(), 3, "control");
    let n = dlna::parse_didl(&didl("Tw\u{1}o")).unwrap().len();
    assert!(n >= 2, "{n} of 3 songs listed");
}

#[test]
fn one_odd_character_does_not_refuse_a_podcast() {
    let feed = |odd: &str| format!(r#"<rss><channel><title>Show</title><item><title>One</title><enclosure url="http://x/1.mp3" type="audio/mpeg"/></item><item><title>T{odd}wo</title><enclosure url="http://x/2.mp3" type="audio/mpeg"/></item></channel></rss>"#);
    assert_eq!(podcasts::parse_feed(&feed("")).unwrap().episodes.len(), 2, "control");
    let r = podcasts::parse_feed(&feed("\u{b}")).map(|f| f.episodes.len());
    assert!(r.is_ok(), "{r:?}");
}

/// http://ann:hunter2@nas/dav with the name and password boxes left empty.
#[tokio::test]
async fn webdav_uses_the_sign_in_in_its_address() {
    init();
    let (url, seen) = server(Duration::ZERO, |_| "HTTP/1.1 401 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()).await;
    let mut acc = Account { kind: Kind::Webdav, name: "nas".into(), url: url.replace("http://", "http://ann:hunter2@") + "/dav", ..Default::default() };
    let said = webdav::connect(&mut acc).await.err().unwrap().1;
    let asked = seen.lock().unwrap().join("\n").to_lowercase();
    assert!(asked.contains("authorization: basic"), "no sign-in was sent at all; said: {said}");
}

/// Subscribe pressed on two podcasts, one right after the other.
#[tokio::test]
async fn two_quick_subscriptions_are_both_kept() {
    // (A store of its own can't be had: these are taken out again.)
    init();
    let one = |n: u8| vec![Item::folder(format!("feed:https://example.com/rv2-{n}"), format!("Show {n}"))];
    let (a, b) = tokio::join!(podcasts::action("subscribe", one(1)), podcasts::action("subscribe", one(2)));
    assert!(a.is_ok() && b.is_ok());
    let n = podcasts::browse("subscriptions").await.ok().unwrap().items.iter().filter(|i| i.id.contains("rv2-")).count();
    let _ = podcasts::action("unsubscribe", [one(1), one(2)].concat()).await;
    assert_eq!(n, 2, "both said \"Subscribed to 1\"");
}

/// Two old files whose names aren't valid text (Linux), different in one such letter.
#[cfg(unix)]
#[test]
fn two_files_have_two_ids() {
    use std::os::unix::ffi::OsStrExt;
    let p = |b: &[u8]| std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b));
    let (a, b) = (crate::library::id_for(&p(b"/m/\xc4rger.mp3")), crate::library::id_for(&p(b"/m/\xd6rger.mp3")));
    assert_ne!(a, b, "one takes the other's place in the library");
}

/// What a server of one's own may send on to, and what it may not.
#[tokio::test]
async fn a_server_sends_on_only_to_itself() {
    let (other, seen) = server(Duration::ZERO, |_| ok("there")).await;
    let to = |url: String| async move {
        let (home, _) = server(Duration::ZERO, move |_| on(302, &url)).await;
        crate::http::own_client(false).get(home).send().await.map_err(|e| unreachable("nas", e).1)
    };
    assert!(to(other.clone()).await.is_ok(), "another port of the same machine");
    let n = seen.lock().unwrap().len();
    let said = to(other.replace("127.0.0.1", "ann:secret@localhost") + "/x?token=T").await.err().unwrap();
    assert!(said.contains("another address (localhost:") && !said.contains("secret") && !said.contains("token"), "{said}");
    assert_eq!(seen.lock().unwrap().len(), n, "never asked");
}

#[test]
fn xml_loses_only_what_it_does_not_allow() {
    let clean = |s: &str| crate::http::clean_xml(s).into_owned();
    assert_eq!(clean("a\u{1}b\u{b}\tc\n&#11;&#x1F;&#233;&#x1F600;&amp;&#;&#xZZ;\u{fffe}\u{1f600}ü"), "ab\tc\n&#233;&#x1F600;&amp;&#;&#xZZ;\u{1f600}ü");
    assert!(matches!(crate::http::clean_xml("plain & odd &#"), std::borrow::Cow::Borrowed(_)));
}
