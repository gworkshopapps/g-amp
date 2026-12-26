//! Synology Audio Station, over the DSM Web API: the same library the
//! DS audio app plays, from home (http://nas:5000) or away (your DDNS
//! address, https://you.synology.me:5001). A QuickConnect ID works too: its
//! addresses at home and away are looked up, like DS audio does.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::*;

const APIS: &[(&str, u64)] = &[
    ("SYNO.API.Auth", 6),
    ("SYNO.AudioStation.Song", 3),
    ("SYNO.AudioStation.Album", 3),
    ("SYNO.AudioStation.Folder", 3),
    ("SYNO.AudioStation.Playlist", 3),
    ("SYNO.AudioStation.Search", 1),
    ("SYNO.AudioStation.Stream", 2),
];

#[derive(Clone)]
struct Api {
    path: String,
    version: u64,
}

#[derive(Clone)]
struct Session {
    /// The address this session signed in at.
    base: String,
    sid: String,
    apis: HashMap<String, Api>,
    at: Instant,
}

fn sessions() -> &'static AsyncMutex<HashMap<String, Session>> {
    static S: OnceLock<AsyncMutex<HashMap<String, Session>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Sign-ins the NAS said no to: the password it was, what it said, and when.
/// Not tried again for each song: DSM locks an address out after a few.
fn refused() -> &'static std::sync::Mutex<HashMap<String, (String, String, Instant)>> {
    static R: OnceLock<std::sync::Mutex<HashMap<String, (String, String, Instant)>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// How long a refused password isn't tried again (DSM counts within 5 minutes).
const REST: Duration = Duration::from_secs(10 * 60);

fn why(code: u64) -> &'static str {
    match code {
        400 => "wrong user name or password",
        401 => "this account is disabled",
        402 => "this account can't use Audio Station",
        403 | 406 => "type your two-step code too (it's asked for once)",
        404 => "that two-step code didn't work",
        407 => "this address is blocked by the NAS after too many tries",
        102 => "Audio Station isn't installed on this NAS",
        105 => "this account can't use Audio Station",
        _ => "it refused",
    }
}

/// What the NAS offers, and the address that answered (DSM can send http on to https).
async fn query_apis(acc: &Account) -> Result<(HashMap<String, Api>, String), ApiError> {
    let names: Vec<&str> = APIS.iter().map(|(n, _)| *n).collect();
    let res = acc
        .http()
        .get(format!("{}/webapi/query.cgi", acc.base()))
        .query(&[("api", "SYNO.API.Info"), ("version", "1"), ("method", "query"), ("query", &names.join(","))])
        .send()
        .await
        .map_err(|e| unreachable(&acc.name, e))?;
    let base = res.url().as_str().split("/webapi/").next().unwrap_or_default().to_owned();
    let body: Value = res
        .json()
        .await
        .map_err(|_| bad_gateway("That address didn't answer like a Synology NAS. Use the DSM address, e.g. http://nas:5000 or https://you.synology.me:5001"))?;
    let mut out = HashMap::new();
    for (name, cap) in APIS {
        let a = &body["data"][name];
        if let (Some(path), Some(max)) = (a["path"].as_str(), a["maxVersion"].as_u64()) {
            let min = a["minVersion"].as_u64().unwrap_or(1);
            out.insert(name.to_string(), Api { path: path.to_owned(), version: (*cap).min(max).max(min) });
        }
    }
    if !out.contains_key("SYNO.AudioStation.Song") {
        return Err(bad_gateway("Audio Station isn't installed on this NAS (Package Center › Audio Station)"));
    }
    Ok((out, base))
}

async fn login(acc: &Account, otp: &str) -> Result<(Session, String), ApiError> {
    let (apis, base) = query_apis(acc).await?;
    let auth = apis.get("SYNO.API.Auth").cloned().unwrap_or(Api { path: "auth.cgi".into(), version: 3 });
    let version = auth.version.to_string();
    let mut q: Vec<(&str, &str)> = vec![
        ("api", "SYNO.API.Auth"),
        ("version", &version),
        ("method", "login"),
        ("account", &acc.username),
        ("passwd", &acc.password),
        ("session", "AudioStation"),
        ("format", "sid"),
    ];
    if !otp.is_empty() {
        q.extend([("otp_code", otp), ("enable_device_token", "yes"), ("device_name", "Gamp")]);
    } else if !acc.token.is_empty() {
        // The trusted-device id from the first two-step sign-in.
        q.push(("device_id", &acc.token));
    }
    // In the body, not the address: addresses end up in logs.
    let res = acc
        .http()
        .post(format!("{base}/webapi/{}", auth.path))
        .form(&q)
        .send()
        .await
        .map_err(|e| unreachable(&acc.name, e))?;
    let body: Value = res.json().await.map_err(|e| bad_gateway(format!("{}: {e}", acc.name)))?;
    if body["success"] != true {
        let code = body["error"]["code"].as_u64().unwrap_or(0);
        let said = format!("{}: {}", if acc.name.is_empty() { "Synology" } else { &acc.name }, why(code));
        if (400..=407).contains(&code) {
            refused().lock().unwrap().insert(acc.id.clone(), (acc.password.clone(), said.clone(), Instant::now()));
        }
        return Err(bad_gateway(said));
    }
    let sid = s(&body["data"]["sid"]);
    let did = s(&body["data"]["did"]);
    Ok((Session { base, sid, apis, at: Instant::now() }, did))
}

/// A QuickConnect ID's addresses: at home first, then from away.
async fn quickconnect(id: &str) -> Option<Vec<String>> {
    let ask = |portal: &str| json!({ "version": 1, "command": "get_server_info", "stop_when_error": false, "stop_when_success": false, "id": portal, "serverID": id, "is_gofile": false });
    let res = client().post("https://global.quickconnect.to/Serv.php").json(&json!([ask("dsm_portal_https"), ask("dsm_portal")])).timeout(Duration::from_secs(8)).send().await.ok()?;
    let v: Value = res.json().await.ok()?;
    let (https, http) = (&v[0], &v[1]);
    if https["errno"] != 0 && http["errno"] != 0 {
        return None;
    }
    let port = |r: &Value, default: u64| u(&r["service"]["port"]).unwrap_or(default);
    let away = |r: &Value, default: u64| u(&r["service"]["ext_port"]).filter(|p| *p > 0).unwrap_or(port(r, default));
    let mut out = Vec::new();
    // Synology's per-NAS names carry a real certificate, even at home.
    for lan in arr(&https["smartdns"]["lan"]) {
        out.push(format!("https://{}:{}", s(lan), port(https, 5001)));
    }
    for i in arr(&http["server"]["interface"]) {
        out.push(format!("http://{}:{}", s(&i["ip"]), port(http, 5000)));
    }
    for host in [s(&https["server"]["ddns"]), s(&https["smartdns"]["external"]), s(&https["smartdns"]["host"])] {
        if !host.is_empty() && host != "NULL" {
            out.push(format!("https://{host}:{}", away(https, 5001)));
        }
    }
    out.dedup();
    Some(out)
}

/// The QuickConnect ID in an address, in any of the forms Synology uses:
/// quickconnect.to/mynas, mynas.quickconnect.to, mynas.de3.quickconnect.to
/// (relay), 192-168-1-2.mynas.direct.quickconnect.to (direct).
fn quickconnect_id(host: &str, path: &str) -> Option<String> {
    if host == "quickconnect.to" {
        return path.split('/').find(|s| !s.is_empty()).map(str::to_owned);
    }
    let labels: Vec<&str> = host.strip_suffix(".quickconnect.to")?.split('.').collect();
    let id = match labels.as_slice() {
        [.., id, "direct"] => id,
        [id, ..] => id,
        [] => return None,
    };
    Some(id.to_string())
}

/// Where to look for the NAS: a QuickConnect ID's addresses, or the
/// address as typed with DSM's port (5000, or 5001 for https) filled in.
async fn addresses(typed: &str) -> Vec<String> {
    let Ok(mut url) = url::Url::parse(typed) else { return vec![typed.to_owned()] };
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let qc = quickconnect_id(&host, url.path());
    // A bare name ("mynas") is a QuickConnect ID or a name on this network.
    let bare = url.port().is_none() && !host.contains('.') && host.parse::<std::net::IpAddr>().is_err() && host != "localhost";
    if url.port().is_none() {
        let _ = url.set_port(Some(if url.scheme() == "https" { 5001 } else { 5000 }));
    }
    let typed = url.as_str().trim_end_matches('/').to_owned();
    let found = match qc.clone().or(bare.then_some(host)).filter(|id| !id.is_empty()) {
        Some(id) => quickconnect(&id).await.unwrap_or_default(),
        None => Vec::new(),
    };
    // A bare name on this network wins over a QuickConnect ID of the same name.
    if qc.is_some() && !found.is_empty() { found } else { std::iter::once(typed).chain(found).collect() }
}

/// Whether DSM answers at `url` (within 4 s).
async fn answers(acc: &Account, url: &str) -> bool {
    let ping = acc.http().get(format!("{url}/webapi/query.cgi")).query(&[("api", "SYNO.API.Info"), ("version", "1"), ("method", "query")]).timeout(Duration::from_secs(4));
    match ping.send().await {
        Ok(r) => r.json::<Value>().await.is_ok_and(|v| v["success"] == true),
        Err(_) => false,
    }
}

/// The first of the account's addresses where DSM answers (all asked at once).
async fn pick(acc: &mut Account) -> Result<(), ApiError> {
    let urls = acc.alt_urls.clone();
    let ok = futures_util::future::join_all(urls.iter().map(|u| answers(acc, u))).await;
    match urls.into_iter().zip(ok).find(|(_, ok)| *ok) {
        Some((url, _)) => {
            acc.url = url;
            Ok(())
        }
        None => Err(bad_gateway(format!("Can't reach {} at {}", acc.name, acc.alt_urls.join(", ")))),
    }
}

pub async fn connect(acc: &mut Account, otp: &str) -> Result<(), ApiError> {
    if acc.username.is_empty() {
        return Err(bad_gateway("Type your DSM user name"));
    }
    acc.alt_urls = addresses(&acc.url).await;
    pick(acc).await?;
    let (session, did) = login(acc, otp).await?;
    if !did.is_empty() {
        acc.token = did;
    }
    sessions().lock().await.insert(acc.id.clone(), session);
    Ok(())
}

async fn session(acc: &Account, fresh: bool) -> Result<Session, ApiError> {
    let mut all = sessions().lock().await;
    if !fresh {
        if let Some(s) = all.get(&acc.id) {
            return Ok(s.clone());
        }
    }
    if let Some((_, said, _)) = refused().lock().unwrap().get(&acc.id).filter(|(p, _, at)| *p == acc.password && at.elapsed() < REST) {
        return Err(bad_gateway(said.clone()));
    }
    let (s, _) = match login(acc, "").await {
        Ok(r) => r,
        // Moved between home and away: sign in where the NAS answers now.
        // (If it still answers here, the sign-in itself failed: say so.)
        Err(e) if acc.alt_urls.len() > 1 && !answers(acc, acc.base()).await => {
            let mut fresh = acc.clone();
            pick(&mut fresh).await.map_err(|_| e)?;
            let r = login(&fresh, "").await?;
            let _ = save_account(fresh).await;
            r
        }
        Err(e) => return Err(e),
    };
    all.insert(acc.id.clone(), s.clone());
    Ok(s)
}

async fn call(acc: &Account, api: &str, method: &str, params: &[(&str, &str)]) -> Result<Value, ApiError> {
    for attempt in 0..2 {
        let sess = session(acc, attempt > 0).await?;
        let Some(a) = sess.apis.get(api) else {
            return Err(bad_gateway(format!("This NAS's Audio Station has no {api}")));
        };
        let version = a.version.to_string();
        let res = match acc
            .http()
            .get(format!("{}/webapi/{}", sess.base, a.path))
            .query(&[("api", api), ("version", &version), ("method", method), ("_sid", &sess.sid)])
            .query(params)
            .send()
            .await
        {
            Ok(r) => r,
            Err(_) if attempt == 0 && acc.alt_urls.len() > 1 => continue,
            Err(e) => return Err(unreachable(&acc.name, e)),
        };
        let body: Value = res.json().await.map_err(|e| bad_gateway(format!("{}: {e}", acc.name)))?;
        if body["success"] == true {
            return Ok(body["data"].clone());
        }
        let code = body["error"]["code"].as_u64().unwrap_or(0);
        // 106, 107, 119: the session ended. Sign in again, once.
        if attempt == 0 && matches!(code, 105 | 106 | 107 | 119) {
            continue;
        }
        return Err(bad_gateway(format!("{}: Audio Station error {code}", acc.name)));
    }
    unreachable!()
}

const EXTRA: (&str, &str) = ("additional", "song_tag,song_audio");

fn song(v: &Value) -> Item {
    let tag = &v["additional"]["song_tag"];
    let audio = &v["additional"]["song_audio"];
    let title = Some(s(&v["title"])).filter(|t| !t.is_empty()).unwrap_or_else(|| stem(&s(&v["path"]).rsplit('/').next().unwrap_or("").to_owned()));
    Item::track(s(&v["id"]), title)
        .by(s(&tag["artist"]))
        .on(s(&tag["album"]))
        .secs(f(&audio["duration"]))
        .no(u(&tag["track"]))
        .info(s(&v["path"]))
}

fn songs(v: &Value) -> Vec<Item> {
    arr(v).iter().map(song).collect()
}

pub async fn browse(acc: &Account, node: &str) -> Result<Listing, ApiError> {
    let (kind, arg) = node.split_once(':').unwrap_or((node, ""));
    Ok(match kind {
        "songs" => Listing::of(songs(
            &call(acc, "SYNO.AudioStation.Song", "list", &[("library", "all"), ("limit", "20000"), ("offset", "0"), ("sort_by", "artist"), EXTRA]).await?["songs"],
        )),
        "albums" => {
            let r = call(acc, "SYNO.AudioStation.Album", "list", &[("library", "all"), ("limit", "5000"), ("offset", "0"), ("sort_by", "display_artist")]).await?;
            let items = arr(&r["albums"])
                .iter()
                .map(|a| {
                    let artist = s(&a["album_artist"]);
                    let id = format!("album:{}\u{1f}{}", s(&a["name"]), artist);
                    Item::folder(id, s(&a["name"])).by(Some(s(&a["display_artist"])).filter(|d| !d.is_empty()).unwrap_or(artist)).info(s(&a["year"]))
                })
                .collect();
            Listing::of(items)
        }
        "album" => {
            let (name, artist) = arg.split_once('\u{1f}').unwrap_or((arg, ""));
            let mut l = Listing::of(songs(
                &call(acc, "SYNO.AudioStation.Song", "list", &[("library", "all"), ("album", name), ("album_artist", artist), ("limit", "1000"), EXTRA]).await?["songs"],
            ));
            l.items.sort_by_key(|i| i.track_no.unwrap_or(u32::MAX));
            l
        }
        "folders" | "folder" => {
            let mut q = vec![("library", "all"), ("limit", "5000"), ("offset", "0"), ("sort_by", "title"), EXTRA];
            if kind == "folder" {
                q.push(("id", arg));
            }
            let r = call(acc, "SYNO.AudioStation.Folder", "list", &q).await?;
            let items = arr(&r["items"])
                .iter()
                .map(|i| if i["type"] == "folder" { Item::folder(format!("folder:{}", s(&i["id"])), s(&i["title"])).info(s(&i["path"])) } else { song(i) })
                .collect();
            Listing::of(items)
        }
        "playlists" => {
            let r = call(acc, "SYNO.AudioStation.Playlist", "list", &[("library", "all"), ("limit", "1000"), ("offset", "0")]).await?;
            Listing::of(arr(&r["playlists"]).iter().map(|p| Item::folder(format!("playlist:{}", s(&p["id"])), s(&p["name"]))).collect())
        }
        "playlist" => {
            let r = call(acc, "SYNO.AudioStation.Playlist", "getinfo", &[("id", arg), ("library", "all"), ("additional", "songs_song_tag,songs_song_audio")]).await?;
            Listing::of(songs(&r["playlists"][0]["additional"]["songs"]))
        }
        _ => return Err(not_found("That list")),
    })
}

pub async fn search(acc: &Account, q: &str) -> Result<Listing, ApiError> {
    let r = call(acc, "SYNO.AudioStation.Search", "list", &[("keyword", q), ("library", "all"), ("limit", "500"), ("offset", "0"), ("sort_by", "title"), EXTRA]).await?;
    Ok(Listing::of(songs(&r["songs"])))
}

pub async fn media(acc: &Account, id: &str) -> Result<Upstream, ApiError> {
    // The stream URL carries the session; check it is still good first.
    let stale = sessions().lock().await.get(&acc.id).is_none_or(|s| s.at.elapsed() > Duration::from_secs(600));
    if stale {
        call(acc, "SYNO.AudioStation.Playlist", "list", &[("library", "all"), ("limit", "1")]).await?;
        if let Some(s) = sessions().lock().await.get_mut(&acc.id) {
            s.at = Instant::now();
        }
    }
    let sess = session(acc, false).await?;
    let a = sess.apis.get("SYNO.AudioStation.Stream").cloned().unwrap_or(Api { path: "AudioStation/stream.cgi".into(), version: 2 });
    let mut url = url::Url::parse(&format!("{}/webapi/{}/0.mp3", sess.base, a.path))?;
    url.query_pairs_mut()
        .append_pair("api", "SYNO.AudioStation.Stream")
        .append_pair("version", &a.version.to_string())
        .append_pair("method", "stream")
        .append_pair("id", id)
        .append_pair("_sid", &sess.sid);
    Ok(Upstream::get(url.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A NAS that takes the sign-in; every request's address and body are kept.
    async fn nas(seen: Arc<Mutex<Vec<(String, String)>>>) -> String {
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri, body: String| {
            seen.lock().unwrap().push((uri.to_string(), body.clone()));
            async move {
                axum::Json(if uri.path().ends_with("query.cgi") {
                    json!({ "success": true, "data": { "SYNO.API.Auth": { "path": "auth.cgi", "minVersion": 1, "maxVersion": 7 }, "SYNO.AudioStation.Song": { "path": "song.cgi", "minVersion": 1, "maxVersion": 3 } } })
                } else if body.contains("passwd=p%26ss+w%C3%B6rd") {
                    json!({ "success": true, "data": { "sid": "S1" } })
                } else {
                    json!({ "success": false, "error": { "code": 400 } })
                })
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        url
    }

    fn account(url: String) -> Account {
        Account { url, username: "ann".into(), password: "p&ss w\u{f6}rd".into(), token: "TRUSTED".into(), ..Account::builtin(Kind::Synology) }
    }

    /// Addresses end up in logs (a proxy's, the NAS's own): nothing secret is in one.
    #[tokio::test]
    async fn the_sign_in_is_not_in_the_address() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let url = nas(seen.clone()).await;
        assert_eq!(login(&account(url), "").await.ok().unwrap().0.sid, "S1");
        login(&account(nas(seen.clone()).await), "123456").await.ok().unwrap();
        for (address, _) in seen.lock().unwrap().iter() {
            assert!(!["passwd", "ann", "TRUSTED", "123456"].iter().any(|x| address.contains(x)), "{address}");
        }
    }

    /// A password changed on the NAS: said for every song, tried once.
    #[tokio::test]
    async fn a_refused_password_is_not_tried_for_every_song() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut acc = Account { id: "synology-refused".into(), password: "old one".into(), ..account(nas(seen.clone()).await) };
        for _ in 0..8 {
            let said = session(&acc, true).await.err().unwrap().1;
            assert!(said.contains("wrong user name or password"), "{said}");
        }
        let tries = || seen.lock().unwrap().iter().filter(|(_, body)| body.contains("passwd=")).count();
        assert_eq!(tries(), 1);
        // The right one is tried at once.
        acc.password = "p&ss w\u{f6}rd".into();
        assert_eq!(session(&acc, true).await.ok().unwrap().sid, "S1");
        assert_eq!(tries(), 2);
    }

    /// DSM can send http on to https: the sign-in goes where that leads.
    #[tokio::test]
    async fn the_sign_in_follows_the_nas_to_its_other_address() {
        let to = nas(Default::default()).await;
        let base = to.clone();
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            let to = format!("{to}{uri}");
            async move { (StatusCode::FOUND, [("location", to)]) }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let first = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await });
        let (session, _) = login(&account(first), "").await.ok().unwrap();
        assert_eq!((session.sid.as_str(), session.base), ("S1", base));
    }

    #[tokio::test]
    async fn typed_addresses_get_dsm_ports() {
        assert_eq!(super::addresses("http://nas.local").await, ["http://nas.local:5000"]);
        assert_eq!(super::addresses("https://you.synology.me").await, ["https://you.synology.me:5001"]);
        assert_eq!(super::addresses("http://192.168.1.20:5000").await, ["http://192.168.1.20:5000"]);
    }

    #[test]
    fn finds_quickconnect_ids_in_every_form() {
        let id = |host: &str, path: &str| super::quickconnect_id(host, path);
        assert_eq!(id("quickconnect.to", "/mynas").as_deref(), Some("mynas"));
        assert_eq!(id("mynas.quickconnect.to", "/").as_deref(), Some("mynas"));
        assert_eq!(id("mynas.de3.quickconnect.to", "/").as_deref(), Some("mynas"));
        assert_eq!(id("192-168-1-2.mynas.direct.quickconnect.to", "/").as_deref(), Some("mynas"));
        assert_eq!(id("you.synology.me", "/"), None);
    }
}
