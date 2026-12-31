//! Faults found in the second round of reading (December 30, 2026), each by the test that showed it.
//! The ignored ones change the environment or the settings: --ignored --test-threads=1.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use crate::sources::{self, Account, Kind};
use crate::store;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-round2-core-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn data() {
    store::init(std::env::temp_dir().join(format!("gamp-core-links-{}", std::process::id())), None);
}

async fn serve(app: axum::Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });
    url
}

/// The laptop slept (Gamp's clock stands still meanwhile), or the NAS started again:
/// DSM has forgotten the session, less than ten minutes later as Gamp counts.
#[tokio::test]
async fn songs_play_on_after_the_nas_forgot_the_session() {
    data();
    let signed: Arc<Mutex<u32>> = Default::default();
    let good = signed.clone();
    let app = axum::Router::new().fallback(move |uri: axum::http::Uri, body: String| {
        let good = good.clone();
        async move {
            use axum::response::IntoResponse;
            let q = uri.query().unwrap_or("");
            let api = |p: &str| json!({ "path": p, "minVersion": 1, "maxVersion": 7 });
            if uri.path().ends_with("query.cgi") {
                return axum::Json(json!({ "success": true, "data": { "SYNO.API.Auth": api("auth.cgi"), "SYNO.AudioStation.Song": api("song.cgi"), "SYNO.AudioStation.Playlist": api("playlist.cgi"), "SYNO.AudioStation.Stream": api("stream.cgi") } })).into_response();
            }
            let mut n = good.lock().unwrap();
            if body.contains("passwd=") {
                *n += 1;
                return axum::Json(json!({ "success": true, "data": { "sid": format!("S{n}") } })).into_response();
            }
            if !q.contains(&format!("_sid=S{n}")) {
                return axum::Json(json!({ "error": { "code": 119 }, "success": false })).into_response();
            }
            if uri.path().contains("stream.cgi") { ([("content-type", "audio/mpeg")], "MUSIC").into_response() } else { axum::Json(json!({ "success": true, "data": {} })).into_response() }
        }
    });
    let url = serve(app).await;
    let acc = Account { id: "synology-r2a".into(), kind: Kind::Synology, name: "nas".into(), url: url.clone(), alt_urls: vec![url], username: "ann".into(), password: "pw".into(), ..Default::default() };
    sources::save_account(acc).await.ok().unwrap();
    let play = || async {
        let r = sources::media("synology-r2a", "music_1", &sources::sign("synology-r2a", "music_1"), &Default::default()).await.map_err(|e| e.1);
        match r {
            Ok(r) => String::from_utf8_lossy(&axum::body::to_bytes(r.into_body(), 9999).await.unwrap()).into_owned(),
            Err(e) => e,
        }
    };
    assert_eq!(play().await, "MUSIC");
    *signed.lock().unwrap() += 1; // the session is gone; the password is still good
    let (one, two) = (play().await, play().await);
    let _ = sources::remove_account("synology-r2a").await;
    assert_eq!((one.as_str(), two.as_str()), ("MUSIC", "MUSIC"), "what the player gets as the song");
}

#[tokio::test]
async fn webdav_shows_songs_whose_names_begin_with_a_number_sign() {
    let r = |href: &str, dir: bool| format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype>{}</d:resourcetype></d:prop></d:propstat></d:response>", if dir { "<d:collection/>" } else { "" });
    let xml = format!(r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">{}{}{}{}{}</d:multistatus>"#, r("/m/", true), r("/m/%231%20Crush.mp3", false), r("/m/%231%20Hits/", true), r("/m/%23recycle/", true), r("/m/Other.mp3", false));
    let app = axum::Router::new().fallback(move || {
        let xml = xml.clone();
        async move { (axum::http::StatusCode::MULTI_STATUS, xml) }
    });
    let acc = Account { id: "webdav-r2a".into(), kind: Kind::Webdav, name: "nas".into(), url: format!("{}/m", serve(app).await), ..Default::default() };
    let l = sources::webdav::browse(&acc, "files").await.ok().unwrap();
    let names: Vec<_> = l.items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(names, ["#1 Hits", "#1 Crush", "Other"]);
}

/// Google Drive on a Mac shows a folder somebody shared (a shortcut) as a link.
#[test]
#[ignore = "alone: it changes the environment or the settings"]
fn a_linked_folder_shows_in_a_cloud_drive() {
    data();
    let home = dir("home");
    std::fs::create_dir_all(home.join("Dropbox/Own")).unwrap();
    std::fs::create_dir_all(home.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(home.join("elsewhere"), home.join("Dropbox/Shared music")).unwrap();
    let was = std::env::var_os("HOME").unwrap();
    unsafe { std::env::set_var("HOME", &home) };
    let l = crate::cloud::browse("cloud-dropbox", "files");
    unsafe { std::env::set_var("HOME", was) };
    let names: Vec<_> = l.ok().unwrap().items.iter().map(|i| i.title.clone()).collect();
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(names, ["Own", "Shared music"]);
}

/// A first look through a big collection takes hours on a NAS; Gamp is closed before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "alone: it changes the environment or the settings"]
async fn what_a_scan_found_is_kept_before_its_end() {
    data();
    let music = dir("music");
    for i in 0..12_000 {
        std::fs::write(music.join(format!("{i}.mp3")), b"x").unwrap();
    }
    let _ = std::fs::remove_file(store::data_dir().join("library.json"));
    store::save_config(store::Config { folders: vec![music.clone()], ..Default::default() }).await.unwrap();
    crate::library::rescan().await;
    let (mut most, mut kept) = (0, false);
    while crate::library::status().await.scanning {
        let n = crate::library::status().await.scanned;
        kept |= store::data_dir().join("library.json").exists();
        most = most.max(n);
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let _ = store::save_config(Default::default()).await;
    let _ = std::fs::remove_dir_all(&music);
    assert!(most > 6000, "looked too late: {most}");
    assert!(kept, "{most} of 12000 files read and nothing of it on the disk: closed now, the next start begins with the first file");
}

/// On Linux `gio mount` answers when the server does, or when a password is typed.
/// (Here a stand-in for the Mac's `open` that takes as long.)
#[test]
#[ignore = "alone: it changes the environment or the settings"]
fn connecting_to_a_share_does_not_stop_everything_else() {
    use std::os::unix::fs::PermissionsExt;
    data();
    let bin = dir("bin");
    std::fs::write(bin.join("open"), "#!/bin/sh\nexec sleep 12\n").unwrap();
    std::fs::set_permissions(bin.join("open"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let was = std::env::var_os("PATH").unwrap();
    unsafe { std::env::set_var("PATH", format!("{}:{}", bin.display(), was.to_string_lossy())) };
    // As Backend::start_on makes it.
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let l = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = l.local_addr().unwrap().port();
    rt.spawn(async move { axum::serve(l, crate::server::router(port, axum::Router::new())).await });
    let outside = tokio::runtime::Runtime::new().unwrap();
    let said = outside.block_on(async {
        let c = reqwest::Client::new();
        let at = |p: &str| format!("http://127.0.0.1:{port}{p}");
        assert!(c.get(at("/api/library/status")).send().await.is_ok());
        for _ in 0..2 {
            let r = c.post(at("/api/mount")).json(&json!({ "url": "smb://nas/music" }));
            tokio::spawn(r.send());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        reqwest::Client::new().get(at("/api/library/status")).timeout(Duration::from_secs(5)).send().await.map(|r| r.status().as_u16()).map_err(|e| e.is_timeout())
    });
    unsafe { std::env::set_var("PATH", was) };
    rt.shutdown_background();
    assert_eq!(said, Ok(200), "Connect to share pressed twice; Err(true): no answer in 5 s to anything, songs included");
}

/// No room for the old app's data at the first start: "all of it another time".
#[test]
fn old_data_comes_along_at_the_next_start_when_there_was_no_room() {
    let root = dir("adopt");
    let (old, new) = (root.join("rocks.winamphub.player"), root.join("co.fillinthe.gamp"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("config.json"), "{}").unwrap();
    std::fs::write(root.join("co.fillinthe.new"), "in the way").unwrap(); // the copy can't be made
    crate::adopt_old_data(&new);
    assert!(!new.exists());
    store::init(new.clone(), None); // start_server goes on
    std::fs::remove_file(root.join("co.fillinthe.new")).unwrap(); // room again
    crate::adopt_old_data(&new);
    let came = new.join("config.json").exists();
    let _ = std::fs::remove_dir_all(&root);
    assert!(came, "the empty folder made in between counts as moved: settings and sign-ins never come");
}
