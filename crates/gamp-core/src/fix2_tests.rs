//! A look at the fixes of the second round (December 30, 2026): what they missed or broke.
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::sources::{self, Account, Kind};
use crate::store;

async fn serve(app: axum::Router) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await });
    url
}

/// The session is good; the songs are gone from the NAS (its answer: JSON, another code).
#[tokio::test]
async fn a_song_that_is_gone_is_no_reason_to_sign_in_again() {
    store::init(std::env::temp_dir().join(format!("gamp-core-links-{}", std::process::id())), None);
    let signed: Arc<Mutex<u32>> = Default::default();
    let n = signed.clone();
    let app = axum::Router::new().fallback(move |uri: axum::http::Uri, body: String| {
        let n = n.clone();
        async move {
            let api = |p: &str| json!({ "path": p, "minVersion": 1, "maxVersion": 7 });
            axum::Json(if uri.path().ends_with("query.cgi") {
                json!({ "success": true, "data": { "SYNO.API.Auth": api("auth.cgi"), "SYNO.AudioStation.Song": api("song.cgi"), "SYNO.AudioStation.Playlist": api("playlist.cgi"), "SYNO.AudioStation.Stream": api("stream.cgi") } })
            } else if body.contains("passwd=") {
                *n.lock().unwrap() += 1;
                json!({ "success": true, "data": { "sid": "S1" } })
            } else if uri.path().contains("stream.cgi") {
                json!({ "success": false, "error": { "code": 408 } })
            } else {
                json!({ "success": true, "data": {} })
            })
        }
    });
    let url = serve(app).await;
    let acc = Account { id: "synology-fx3".into(), kind: Kind::Synology, name: "nas".into(), url: url.clone(), alt_urls: vec![url], username: "ann".into(), password: "pw".into(), ..Default::default() };
    sources::save_account(acc).await.ok().unwrap();
    for i in 0..5 {
        let id = format!("music_{i}");
        let r = sources::media("synology-fx3", &id, &sources::sign("synology-fx3", &id), &Default::default()).await;
        assert!(r.is_err());
    }
    let _ = sources::remove_account("synology-fx3").await;
    assert_eq!(*signed.lock().unwrap(), 1, "sign-ins for 5 songs that are gone, the session good all along");
}

/// QNAP's recycle bin, in every share.
#[tokio::test]
async fn webdav_hides_the_recycle_bin_of_a_qnap() {
    let r = |href: &str| format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>");
    let xml = format!(r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">{}{}{}{}</d:multistatus>"#, r("/m/"), r("/m/%40Recycle/"), r("/m/%40Recently-Snapshot/"), r("/m/Own/"));
    let app = axum::Router::new().fallback(move || {
        let xml = xml.clone();
        async move { (axum::http::StatusCode::MULTI_STATUS, xml) }
    });
    let acc = Account { id: "webdav-fx3".into(), kind: Kind::Webdav, name: "nas".into(), url: format!("{}/m", serve(app).await), ..Default::default() };
    let l = sources::webdav::browse(&acc, "files").await.ok().unwrap();
    assert_eq!(l.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Own"]);
}

/// No room at the first start; Gamp was set up meanwhile (volume, reports off, a key), no song opened.
#[test]
fn settings_made_meanwhile_stay() {
    let root = std::env::temp_dir().join(format!("gamp-fix2-adopt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (old, new) = (root.join("rocks.winamphub.player"), root.join("co.fillinthe.gamp"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::create_dir_all(&new).unwrap();
    std::fs::write(root.join("co.fillinthe.again"), "").unwrap();
    std::fs::write(old.join("session.json"), json!({ "volume": 1.0, "tracks": [{ "path": "/m/a.mp3" }] }).to_string()).unwrap();
    std::fs::write(new.join("session.json"), json!({ "volume": 0.3, "stats_told": true, "stats_off": true, "keys": { "play:next": "N" }, "tracks": [] }).to_string()).unwrap();
    crate::adopt_old_data(&new);
    let s: Value = serde_json::from_slice(&std::fs::read(new.join("session.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!((s["tracks"].as_array().map(Vec::len), &s["volume"], &s["stats_off"], &s["keys"]["play:next"]), (Some(1), &json!(0.3), &json!(true), &json!("N")), "songs of the old list; volume, reports off and a key set in Gamp");
}
