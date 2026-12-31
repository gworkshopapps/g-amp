//! Scrobbling to ListenBrainz and Last.fm. A background thread sends "now
//! playing" and finished plays; plays that don't go through wait in a queue
//! file in the data folder and are sent again later, in batches.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::http::client;

const LB_API: &str = "https://api.listenbrainz.org/1";
const LASTFM_API: &str = "https://ws.audioscrobbler.com/2.0/";
const LASTFM_KEY: Option<&str> = option_env!("GAMP_LASTFM_KEY");
const LASTFM_SECRET: Option<&str> = option_env!("GAMP_LASTFM_SECRET");
const QUEUE_FILE: &str = "scrobble-queue.json";
const QUEUE_CAP: usize = 1000;
const LB_BATCH: usize = 100;
const LASTFM_BATCH: usize = 50;
// ponytail: fixed retry gap; exponential backoff if a service ever complains.
const RETRY: Duration = Duration::from_secs(300);
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub artist: String,
    pub title: String,
    pub album: String,
    /// Seconds, when known.
    pub duration: Option<f64>,
}

impl Track {
    fn usable(&self) -> bool {
        !self.artist.trim().is_empty() && !self.title.trim().is_empty()
    }

    fn seconds(&self) -> Option<f64> {
        self.duration.filter(|d| d.is_finite() && *d > 0.0)
    }
}

/// A signed-in account. No Debug on purpose: these hold secrets.
#[derive(Clone)]
pub enum Service {
    ListenBrainz { token: String },
    LastFm { session_key: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    ListenBrainz,
    LastFm,
}

impl Service {
    fn kind(&self) -> Kind {
        match self {
            Service::ListenBrainz { .. } => Kind::ListenBrainz,
            Service::LastFm { .. } => Kind::LastFm,
        }
    }
}

/// A play waiting to be sent to one service.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Queued {
    service: Kind,
    track: Track,
    at: i64,
}

/// The service turned the submission down for good: sending it again won't help.
#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

pub fn lastfm_available() -> bool {
    lastfm_creds().is_ok()
}

fn lastfm_creds() -> anyhow::Result<(&'static str, &'static str)> {
    match (LASTFM_KEY, LASTFM_SECRET) {
        (Some(k), Some(s)) if !k.is_empty() && !s.is_empty() => Ok((k, s)),
        _ => bail!("Last.fm isn't available in this build of Gamp."),
    }
}

enum Cmd {
    Services(Vec<Service>),
    NowPlaying(Track),
    Played,
}

pub struct Scrobbler {
    tx: Sender<Cmd>,
    path: PathBuf,
    /// The services signed in to, and what waits for them (on disk too).
    waiting: Waiting,
}

type Waiting = Arc<Mutex<(Vec<Kind>, Vec<Queued>)>>;

impl Scrobbler {
    pub fn new(data_dir: &Path) -> Scrobbler {
        let (tx, rx) = mpsc::channel();
        let path = data_dir.join(QUEUE_FILE);
        let worker = Worker::new(path.clone());
        let waiting = worker.queue.clone();
        let spawned = std::thread::Builder::new().name("gamp-scrobble".into()).spawn(move || worker.run(rx));
        if let Err(e) = spawned {
            log::warn!("scrobbling is off: {e}");
        }
        Scrobbler { tx, path, waiting }
    }

    pub fn set_services(&self, mut services: Vec<Service>) {
        services.retain(|s| s.kind() != Kind::LastFm || lastfm_available());
        self.waiting.lock().unwrap().0 = services.iter().map(Service::kind).collect();
        let _ = self.tx.send(Cmd::Services(services));
    }

    pub fn now_playing(&self, t: &Track) {
        if t.usable() {
            let _ = self.tx.send(Cmd::NowPlaying(t.clone()));
        }
    }

    /// A play that counts (see `rule_met`), which started at `started_unix`.
    pub fn played(&self, t: &Track, started_unix: i64) {
        if t.usable() {
            // On disk here and now: the thread may be busy sending for a while,
            // and Gamp may be closed before it gets to this one.
            let mut w = self.waiting.lock().unwrap();
            for service in w.0.clone() {
                push(&mut w.1, Queued { service, track: t.clone(), at: started_unix });
            }
            save(&self.path, &w.1);
            drop(w);
            let _ = self.tx.send(Cmd::Played);
        }
    }

    /// Last.fm's rule: the track is over 30 s and half of it, or 4 minutes,
    /// whichever comes first, was heard. Unknown length (a stream): 4 minutes.
    pub fn rule_met(duration: Option<f64>, listened: f64) -> bool {
        match duration.filter(|d| d.is_finite() && *d > 0.0) {
            Some(d) => d > 30.0 && listened >= (d / 2.0).min(240.0),
            None => listened >= 240.0,
        }
    }
}

struct Worker {
    path: PathBuf,
    queue: Waiting,
    services: Vec<Service>,
    retry_at: Option<Instant>,
}

impl Worker {
    fn new(path: PathBuf) -> Worker {
        Worker { queue: Arc::new(Mutex::new((Vec::new(), load_queue(&path)))), path, services: Vec::new(), retry_at: None }
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        loop {
            let wait = self.retry_at.map_or(Duration::from_secs(3600), |t| t.saturating_duration_since(Instant::now()));
            match rx.recv_timeout(wait) {
                Ok(Cmd::Services(s)) => {
                    self.services = s;
                    self.flush();
                }
                Ok(Cmd::NowPlaying(t)) => self.now_playing(t),
                Ok(Cmd::Played) => self.flush(),
                Err(RecvTimeoutError::Timeout) => self.flush(),
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn now_playing(&self, t: Track) {
        for s in self.services.clone() {
            let t = t.clone();
            let sent = block(async move {
                match s {
                    Service::ListenBrainz { token } => lb_post(token, lb_body("playing_now", vec![lb_listen(&t, None)])).await,
                    Service::LastFm { session_key } => {
                        let (key, secret) = lastfm_creds()?;
                        lastfm_post(lastfm_request("track.updateNowPlaying", key, secret, Some(&session_key), now_playing_params(&t))).await.map(drop)
                    }
                }
            });
            if let Err(e) = sent {
                log::info!("now playing not sent: {e}");
            }
        }
    }

    /// Sends what's queued for each signed-in service, a batch at a time.
    fn flush(&mut self) {
        self.flush_with(|s, batch| block(submit(s.clone(), batch)));
    }

    fn flush_with(&mut self, mut send: impl FnMut(&Service, Vec<Queued>) -> anyhow::Result<()>) {
        self.retry_at = None;
        for s in self.services.clone() {
            let kind = s.kind();
            let most = if kind == Kind::ListenBrainz { LB_BATCH } else { LASTFM_BATCH };
            let mut size = most;
            loop {
                let batch: Vec<Queued> = self.queue.lock().unwrap().1.iter().filter(|q| q.service == kind).take(size).cloned().collect();
                if batch.is_empty() {
                    break;
                }
                let n = batch.len();
                match send(&s, batch.clone()) {
                    Ok(()) => {}
                    // One bad play turns the whole batch down: halve it until only that one is left.
                    Err(e) if e.is::<Refused>() && n > 1 => {
                        size = n / 2;
                        continue;
                    }
                    Err(e) if e.is::<Refused>() => log::warn!("dropped a scrobble: {e}"),
                    Err(e) => {
                        log::info!("{n} scrobbles wait for a retry: {e}");
                        self.retry_at = Some(Instant::now() + RETRY);
                        break;
                    }
                }
                size = most;
                let mut w = self.queue.lock().unwrap();
                remove(&mut w.1, batch);
                save(&self.path, &w.1);
            }
        }
    }
}

fn save(path: &Path, queue: &[Queued]) {
    if let Err(e) = save_queue(path, queue) {
        log::warn!("couldn't save the scrobble queue: {e}");
    }
}

async fn submit(s: Service, batch: Vec<Queued>) -> anyhow::Result<()> {
    match s {
        Service::ListenBrainz { token } => {
            let kind = if batch.len() == 1 { "single" } else { "import" };
            lb_post(token, lb_body(kind, batch.iter().map(|q| lb_listen(&q.track, Some(q.at))).collect())).await
        }
        Service::LastFm { session_key } => {
            let (key, secret) = lastfm_creds()?;
            // Plays Last.fm ignores (too old, filtered) count as done.
            lastfm_post(lastfm_request("track.scrobble", key, secret, Some(&session_key), scrobble_params(&batch))).await.map(drop)
        }
    }
}

fn push(queue: &mut Vec<Queued>, q: Queued) {
    queue.push(q);
    if queue.len() > QUEUE_CAP {
        queue.drain(..queue.len() - QUEUE_CAP);
    }
}

/// Takes out the batch just sent. (New plays may have come in behind it, and the oldest gone.)
fn remove(queue: &mut Vec<Queued>, mut sent: Vec<Queued>) {
    queue.retain(|q| match sent.iter().position(|s| s == q) {
        Some(i) => {
            sent.remove(i);
            false
        }
        None => true,
    });
}

fn load_queue(path: &Path) -> Vec<Queued> {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Written beside, then renamed, like the store's files.
fn save_queue(path: &Path, queue: &[Queued]) -> anyhow::Result<()> {
    if queue.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec(queue)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Runs network work on this module's own runtime and waits for it. That
/// runtime lives for the whole run, so this works from any thread, inside
/// an async task or not, and pooled connections never outlive it.
fn block<T: Send + 'static>(work: impl Future<Output = anyhow::Result<T>> + Send + 'static) -> anyhow::Result<T> {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let rt = RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().thread_name("gamp-scrobble-net").build().expect("scrobble runtime")
    });
    let (tx, rx) = mpsc::sync_channel(1);
    rt.spawn(async move {
        let _ = tx.send(work.await);
    });
    rx.recv().unwrap_or_else(|_| Err(anyhow!("the network task stopped")))
}

// ListenBrainz

fn lb_listen(t: &Track, at: Option<i64>) -> Value {
    let mut info = json!({
        "media_player": "Gamp",
        "submission_client": "Gamp",
        "submission_client_version": env!("CARGO_PKG_VERSION"),
    });
    if let Some(d) = t.seconds() {
        info["duration_ms"] = json!((d * 1000.0).round() as i64);
    }
    let mut meta = json!({ "artist_name": t.artist.trim(), "track_name": t.title.trim(), "additional_info": info });
    if !t.album.trim().is_empty() {
        meta["release_name"] = json!(t.album.trim());
    }
    let mut listen = json!({ "track_metadata": meta });
    if let Some(at) = at {
        listen["listened_at"] = json!(at);
    }
    listen
}

fn lb_body(listen_type: &str, payload: Vec<Value>) -> Value {
    json!({ "listen_type": listen_type, "payload": payload })
}

async fn lb_post(token: String, body: Value) -> anyhow::Result<()> {
    let res = client()
        .post(format!("{LB_API}/submit-listens"))
        .header("Authorization", format!("Token {token}"))
        .timeout(TIMEOUT)
        .json(&body)
        .send()
        .await?;
    let status = res.status();
    if status.is_success() {
        return Ok(());
    }
    let text = crate::http::text(res).await.unwrap_or_default();
    let why = serde_json::from_str::<Value>(&text).ok().and_then(|v| v["error"].as_str().map(str::to_string)).unwrap_or_default();
    let msg = format!("ListenBrainz {status} {why}");
    if status == reqwest::StatusCode::BAD_REQUEST { Err(Refused(msg).into()) } else { Err(anyhow!(msg)) }
}

/// Checks a ListenBrainz user token; returns the account's user name.
pub fn listenbrainz_check(token: &str) -> anyhow::Result<String> {
    let token = token.trim().to_string();
    if token.is_empty() {
        bail!("Paste your ListenBrainz user token first.");
    }
    block(async move {
        let res = client().get(format!("{LB_API}/validate-token")).header("Authorization", format!("Token {token}")).timeout(TIMEOUT).send().await?;
        let status = res.status();
        let v: Value = crate::http::json(res).await.with_context(|| format!("ListenBrainz answered {status}"))?;
        if v["valid"].as_bool() != Some(true) {
            bail!("ListenBrainz didn't accept that token.");
        }
        v["user_name"].as_str().map(str::to_string).context("ListenBrainz sent no user name")
    })
}

// Last.fm

fn md5_hex(s: &str) -> String {
    hex::encode(Md5::digest(s.as_bytes()))
}

/// Adds api_sig: every parameter sorted by name (byte order, so artist[10]
/// comes before artist[1]), name then value, then the secret, MD5'd.
/// `format` goes on after, since the signature leaves it out.
fn sign(mut params: Vec<(String, String)>, secret: &str) -> Vec<(String, String)> {
    params.sort_by(|a, b| a.0.cmp(&b.0));
    let mut s: String = params.iter().map(|(k, v)| format!("{k}{v}")).collect();
    s.push_str(secret);
    params.push(("api_sig".into(), md5_hex(&s)));
    params.push(("format".into(), "json".into()));
    params
}

fn lastfm_request(method: &str, key: &str, secret: &str, session: Option<&str>, mut params: Vec<(String, String)>) -> Vec<(String, String)> {
    params.push(("method".into(), method.into()));
    params.push(("api_key".into(), key.into()));
    if let Some(sk) = session {
        params.push(("sk".into(), sk.into()));
    }
    sign(params, secret)
}

fn track_params(t: &Track, suffix: &str, out: &mut Vec<(String, String)>) {
    out.push((format!("artist{suffix}"), t.artist.trim().into()));
    out.push((format!("track{suffix}"), t.title.trim().into()));
    if !t.album.trim().is_empty() {
        out.push((format!("album{suffix}"), t.album.trim().into()));
    }
    if let Some(d) = t.seconds() {
        out.push((format!("duration{suffix}"), (d.round() as i64).to_string()));
    }
}

fn now_playing_params(t: &Track) -> Vec<(String, String)> {
    let mut out = Vec::new();
    track_params(t, "", &mut out);
    out
}

fn scrobble_params(batch: &[Queued]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (i, q) in batch.iter().enumerate() {
        let suffix = format!("[{i}]");
        track_params(&q.track, &suffix, &mut out);
        out.push((format!("timestamp{suffix}"), q.at.to_string()));
    }
    out
}

/// POSTs a signed call (secrets in the body, never the URL) and returns its
/// JSON, or Last.fm's own error.
async fn lastfm_post(params: Vec<(String, String)>) -> anyhow::Result<Value> {
    let res = client().post(LASTFM_API).timeout(TIMEOUT).form(&params).send().await?;
    let status = res.status();
    let v: Value = crate::http::json(res).await.with_context(|| format!("Last.fm answered {status}"))?;
    let Some(code) = v["error"].as_i64() else { return Ok(v) };
    let msg = match code {
        9 => "Sign in to Last.fm again.".to_string(),
        14 => "Approve Gamp on the Last.fm page first, then try again.".to_string(),
        _ => format!("Last.fm: {} (error {code})", v["message"].as_str().unwrap_or("request failed")),
    };
    // 6: invalid parameters. Everything else may pass on a later try.
    if code == 6 { Err(Refused(msg).into()) } else { Err(anyhow!(msg)) }
}

/// Starts a Last.fm sign-in: a request token, and the page where you approve it.
pub fn lastfm_start() -> anyhow::Result<(String, String)> {
    let (key, secret) = lastfm_creds()?;
    let v = block(lastfm_post(lastfm_request("auth.getToken", key, secret, None, Vec::new())))?;
    let token = v["token"].as_str().filter(|t| !t.is_empty()).context("Last.fm sent no token")?.to_string();
    let url = format!("https://www.last.fm/api/auth/?api_key={key}&token={}", urlencoding::encode(&token));
    Ok((token, url))
}

/// Finishes it once approved: the session key, and the user name.
pub fn lastfm_finish(token: &str) -> anyhow::Result<(String, String)> {
    let (key, secret) = lastfm_creds()?;
    let params = vec![("token".to_string(), token.trim().to_string())];
    let v = block(lastfm_post(lastfm_request("auth.getSession", key, secret, None, params)))?;
    let s = &v["session"];
    let sk = s["key"].as_str().filter(|k| !k.is_empty()).context("Last.fm sent no session")?;
    Ok((sk.to_string(), s["name"].as_str().unwrap_or_default().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(artist: &str, title: &str, album: &str, duration: Option<f64>) -> Track {
        Track { artist: artist.into(), title: title.into(), album: album.into(), duration }
    }

    fn get<'a>(p: &'a [(String, String)], k: &str) -> Option<&'a str> {
        p.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }

    #[test]
    fn md5_and_api_sig() {
        // RFC 1321 test vector.
        assert_eq!(md5_hex("abc"), "900150983cd24fb0d6963f7d28e17f72");
        // Last.fm's own signature example, hashed with the system md5 tool.
        let p = sign(vec![("token".into(), "xxxxxxx".into()), ("method".into(), "auth.getSession".into()), ("api_key".into(), "xxxxxxxx".into())], "mysecret");
        assert_eq!(get(&p, "api_sig"), Some("68afb32bee072407a63b6c41f3e1e2b4"));
        assert_eq!(p.last().unwrap(), &("format".to_string(), "json".to_string()));
    }

    #[test]
    fn sig_sorts_by_byte_order() {
        let batch: Vec<Queued> = (0..11).map(|i| Queued { service: Kind::LastFm, track: track("A", "T", "", None), at: i }).collect();
        let p = lastfm_request("track.scrobble", "KEY", "SECRET", Some("SK"), scrobble_params(&batch));
        let names: Vec<&str> = p.iter().map(|(n, _)| n.as_str()).collect();
        let i10 = names.iter().position(|n| *n == "artist[10]").unwrap();
        let i1 = names.iter().position(|n| *n == "artist[1]").unwrap();
        assert!(i10 < i1);
        let mut signed: Vec<_> = p.iter().filter(|(n, _)| n != "api_sig" && n != "format").cloned().collect();
        signed.sort();
        let s: String = signed.iter().map(|(k, v)| format!("{k}{v}")).collect::<String>() + "SECRET";
        assert_eq!(get(&p, "api_sig"), Some(md5_hex(&s).as_str()));
    }

    #[test]
    fn rule_table() {
        let cases = [
            (Some(20.0), 20.0, false),   // too short to count
            (Some(30.0), 30.0, false),   // must be over 30 s
            (Some(31.0), 15.4, false),
            (Some(31.0), 15.5, true),    // half
            (Some(200.0), 99.0, false),
            (Some(200.0), 100.0, true),
            (Some(600.0), 239.0, false),
            (Some(600.0), 240.0, true),  // 4 minutes beats half
            (None, 239.0, false),
            (None, 240.0, true),
            (Some(0.0), 240.0, true),    // 0: unknown
            (Some(f64::NAN), 100.0, false),
        ];
        for (d, l, want) in cases {
            assert_eq!(Scrobbler::rule_met(d, l), want, "{d:?} {l}");
        }
    }

    #[test]
    fn queue_round_trip_and_cap() {
        let dir = std::env::temp_dir().join(format!("gamp-scrobble-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(QUEUE_FILE);
        let mut q = Vec::new();
        for i in 0..(QUEUE_CAP as i64 + 5) {
            push(&mut q, Queued { service: if i % 2 == 0 { Kind::ListenBrainz } else { Kind::LastFm }, track: track("A", &format!("T{i}"), "Al", Some(181.5)), at: i });
        }
        assert_eq!(q.len(), QUEUE_CAP);
        assert_eq!(q[0].at, 5, "oldest dropped first");
        save_queue(&path, &q).unwrap();
        assert_eq!(load_queue(&path), q);
        let sent = vec![q[0].clone(), q[2].clone()];
        remove(&mut q, sent);
        assert_eq!(q.iter().take(3).map(|x| x.at).collect::<Vec<_>>(), vec![6, 8, 9]);
        save_queue(&path, &[]).unwrap();
        assert!(!path.exists());
        assert!(load_queue(&path).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A play the service refuses is dropped alone, not with the whole batch.
    #[test]
    fn one_bad_play_does_not_take_the_others() {
        let dir = std::env::temp_dir().join(format!("gamp-scrobble-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = Worker::new(dir.join(QUEUE_FILE));
        w.services = vec![Service::ListenBrainz { token: "t".into() }];
        w.queue.lock().unwrap().1 = (0..150).map(|at| Queued { service: Kind::ListenBrainz, track: track("A", "T", "", None), at }).collect();
        let (mut sent, mut calls) = (Vec::new(), 0);
        w.flush_with(|_, batch| {
            calls += 1;
            if batch.iter().any(|q| q.at == 37 || q.at == 120) {
                return Err(Refused("bad".into()).into());
            }
            sent.extend(batch.iter().map(|q| q.at));
            Ok(())
        });
        assert_eq!(sent, (0..150).filter(|a| *a != 37 && *a != 120).collect::<Vec<_>>());
        assert!(w.queue.lock().unwrap().1.is_empty() && w.retry_at.is_none());
        assert!(calls < 60, "{calls} calls");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn listenbrainz_bodies() {
        let t = track(" Rick Astley ", "Never Gonna Give You Up", "Whenever You Need Somebody", Some(213.4));
        let b = lb_body("single", vec![lb_listen(&t, Some(1_443_521_965))]);
        assert_eq!(b["listen_type"], "single");
        let l = &b["payload"][0];
        assert_eq!(l["listened_at"], 1_443_521_965);
        assert_eq!(l["track_metadata"]["artist_name"], "Rick Astley");
        assert_eq!(l["track_metadata"]["track_name"], "Never Gonna Give You Up");
        assert_eq!(l["track_metadata"]["release_name"], "Whenever You Need Somebody");
        assert_eq!(l["track_metadata"]["additional_info"]["duration_ms"], 213_400);
        assert_eq!(l["track_metadata"]["additional_info"]["submission_client"], "Gamp");
        // Playing now: no timestamp; no album or length when unknown.
        let np = lb_listen(&track("A", "T", "", None), None);
        assert!(np.get("listened_at").is_none());
        assert!(np["track_metadata"].get("release_name").is_none());
        assert!(np["track_metadata"]["additional_info"].get("duration_ms").is_none());
    }

    #[test]
    fn lastfm_bodies() {
        let np = lastfm_request("track.updateNowPlaying", "KEY", "SECRET", Some("SK"), now_playing_params(&track("A", "T", "Al", Some(200.6))));
        for (k, v) in [("artist", "A"), ("track", "T"), ("album", "Al"), ("duration", "201"), ("method", "track.updateNowPlaying"), ("api_key", "KEY"), ("sk", "SK"), ("format", "json")] {
            assert_eq!(get(&np, k), Some(v), "{k}");
        }
        let batch = [
            Queued { service: Kind::LastFm, track: track("A", "T", "", None), at: 100 },
            Queued { service: Kind::LastFm, track: track("B", "U", "Al", Some(60.0)), at: 200 },
        ];
        let p = scrobble_params(&batch);
        for (k, v) in [("artist[0]", "A"), ("track[0]", "T"), ("timestamp[0]", "100"), ("artist[1]", "B"), ("album[1]", "Al"), ("duration[1]", "60"), ("timestamp[1]", "200")] {
            assert_eq!(get(&p, k), Some(v), "{k}");
        }
        assert!(get(&p, "album[0]").is_none() && get(&p, "duration[0]").is_none());
        // Sign-in calls carry no session key.
        assert!(get(&lastfm_request("auth.getToken", "KEY", "SECRET", None, Vec::new()), "sk").is_none());
    }

    #[test]
    fn skips_untitled_tracks() {
        assert!(!track("", "T", "", None).usable());
        assert!(!track("A", "  ", "", None).usable());
        assert!(track("A", "T", "", None).usable());
    }
}
