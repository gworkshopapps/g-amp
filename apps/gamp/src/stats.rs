//! Usage and problem reports, the same as the other GWorkshop apps (GCarve,
//! GBurn, GSketch) and to the same server: a count each time Gamp opens
//! (with its version, system and language) and a short report when
//! something goes wrong (only wording Gamp itself holds, never what filled
//! it in, plus Gamp's version and the system). The server keeps day counts
//! and problem reports (30 days), nothing that says who sent them: no
//! account, no id, no IP address. Gamp says so on the first start;
//! Options turns it off, and Delete my data… erases what Gamp keeps.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// GWorkshop's server, as the other apps use.
const BASE: &str = "https://gcarve.app";
/// Where Gamp 0.3.30 kept per-install stats; still erases them on request.
const OLD: &str = "https://gampapp.com/api/stats/delete";

fn post(url: &str, body: serde_json::Value) -> bool {
    // Tests stay offline, except the end-to-end run against the live server.
    if cfg!(test) && std::env::var_os("GAMP_E2E").is_none() {
        return false;
    }
    let client = reqwest::blocking::Client::builder().user_agent(concat!("Gamp/", env!("CARGO_PKG_VERSION"))).timeout(Duration::from_secs(8)).build();
    client.ok().and_then(|c| c.post(url).header("Content-Type", "application/json").body(body.to_string()).send().ok()).is_some_and(|r| r.status().is_success())
}

fn background(url: String, body: serde_json::Value) {
    let _ = std::thread::Builder::new().name("gamp-reports".into()).spawn(move || post(&url, body));
}

fn system() -> String {
    format!("{} {}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Gamp opened: one count for the day (detail: version, system, language).
pub fn opened(lang: &str) {
    let detail = format!("{} {} {lang}", env!("CARGO_PKG_VERSION"), system());
    background(format!("{BASE}/api/event"), serde_json::json!({ "name": "gamp-open", "detail": detail }));
}

/// Something went wrong: reported only as wording Gamp itself holds (see
/// `safe`), and each wording once per run, so a list of failing tracks is
/// one report.
pub fn problem(message: &str, why: Option<String>) {
    static SENT: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let Some(mut message) = safe(message) else { return };
    if let Some(why) = why {
        message = format!("{message} [{why}]");
    }
    if !SENT.lock().unwrap().get_or_insert_with(HashSet::new).insert(message.clone()) {
        return;
    }
    let body = serde_json::json!({
        "source": "app",
        "message": format!("Gamp: {message}"),
        "where": format!("Gamp v{} {}", env!("CARGO_PKG_VERSION"), system()),
    });
    background(format!("{BASE}/api/error"), body);
}

/// Erases what Gamp 0.3.30 sent under this install's id (waits a few
/// seconds at most). Once it's gone, `old_gone` says so and the id is
/// dropped from the session; until then every start tries again.
pub fn forget_old(id: &str) {
    if !id.is_empty() && post(OLD, serde_json::json!({ "id": id })) {
        OLD_GONE.store(true, Ordering::Relaxed);
    }
}

static OLD_GONE: AtomicBool = AtomicBool::new(false);

pub fn old_gone() -> bool {
    OLD_GONE.load(Ordering::Relaxed)
}

/// What may leave the computer: nothing that came from outside Gamp's own
/// code. A message is sent only when it is one of Gamp's fixed wordings
/// (the keys of the translation tables, with `{}` still unfilled), and a
/// crash only as the place in Gamp's source. Anything else (a server's
/// reply, a file name, a title) is not sent at all.
pub fn safe(message: &str) -> Option<String> {
    if message.contains("CRASHED") || message.contains("panicked") {
        let place = message.split_whitespace().map(|w| w.trim_end_matches(':').replace('\\', "/")).find(|w| w.contains(".rs:")).and_then(|w| {
            // The first source place is the panic's own (what follows is its message).
            // A library's own folder ("wgpu-24.0.1/src/x.rs:1:1", "library/core/src/x.rs:1:1"),
            // never the folders above it (they hold the home folder's name).
            let w = match (w.find("/registry/src/"), w.find("/rustc/")) {
                (Some(i), _) => w[i + 14..].split_once('/').map(|(_, rest)| rest.to_string())?,
                (None, Some(i)) => w[i + 7..].split_once('/').map(|(_, rest)| rest.to_string())?,
                _ => w,
            };
            ((w.starts_with("apps/") || w.starts_with("crates/") || w.contains("/src/"))
                && !w.starts_with('/')
                && w.contains(".rs:")
                && w.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.' | ':')))
            .then_some(w)
        });
        return Some(format!("Crashed at {}", place.as_deref().unwrap_or("an unknown place")));
    }
    gamp_ui::lang::table(1).contains_key(message).then(|| message.to_string())
}

/// File types a report may name: fixed words, so nothing from the file
/// itself (its name, its folder) can go with it.
const KINDS: &[&str] = &[
    "mp3", "mp2", "flac", "m4a", "m4b", "mp4", "aac", "ogg", "oga", "opus", "wav", "aif", "aiff", "alac", "mka", "webm", "caf", "wv", "wma", "asf", "ape", "mpc",
    "ac3", "dts", "dsf", "dff", "mid", "midi", "amr", "tta", "spx", "ra", "mod", "xm", "it", "s3m",
];

/// Why something failed, as Gamp's own fixed words, picked from the error
/// the person saw (which itself is never sent), plus the file's type when
/// it's a known one: "unsupported format: wma".
pub fn why(error: &str, kind: Option<&str>) -> String {
    let mut reason = reason(error).to_string();
    // ponytail: an unknown error still says its OS error number (a number only, nothing personal).
    if reason == "other" {
        if let Some(n) = os_error(error) {
            reason = format!("other (os error {n})");
        }
    }
    match kind.and_then(|k| KINDS.iter().find(|w| **w == k)) {
        Some(k) => format!("{reason}: {k}"),
        None => reason,
    }
}

/// The same for a file that couldn't be written: what it was (Gamp's own word)
/// and the error's kind by name and number, whatever language the system speaks.
pub fn why_io(what: &'static str, e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(n) => format!("{what}: {:?}, os error {n}", e.kind()),
        None => format!("{what}: {:?}", e.kind()),
    }
}

/// What macOS and Linux say when a disk, stick or network share stops answering.
const DRIVE: &str = "input/output error";

/// The error as the person sees it: the system's words for a failing drive
/// don't say it's the drive.
pub fn shown(error: String) -> String {
    if error.to_lowercase().contains(DRIVE) {
        return "the disk or network drive can't be read".into();
    }
    error
}

fn os_error(error: &str) -> Option<u32> {
    let rest = &error[error.rfind("os error ")? + 9..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn reason(error: &str) -> &'static str {
    let e = error.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    // Windows words its errors differently: "cannot find the path specified (os error 3)", "device is not ready (os error 21)".
    if has(&["no such file", "os error 2)", "os error 3)", "os error 21)", "cannot find", "not found", "404", "isn't there", "is gone"]) {
        "not found"
    } else if has(&["permission", "os error 13", "401", "403", "denied", "it refused", "sign-in"]) {
        "no access"
    } else if has(&["used by another process", "os error 32)", "os error 33)"]) {
        "file in use"
    } else if has(&[DRIVE]) {
        "drive can't be read"
    } else if has(&["unsupported", "no audio in", "codec", "can't seek"]) {
        "unsupported format"
    } else if has(&["malformed", "decode", "invalid", "end of stream", "unexpected eof"]) {
        "damaged file"
    } else if has(&["timed out", "timeout", "connect", "dns", "request", "network", "reset", "http", "too long to answer", "nothing answered", "can't reach", "it answered", "certificate", "the station"]) {
        "network"
    } else if has(&["output device"]) {
        "no sound output"
    } else if has(&["file is empty"]) {
        "empty file"
    } else if has(&["couldn't be opened", "couldn't open the next"]) {
        // (The decoder itself broke off: the crash is reported by itself.)
        "couldn't be opened"
    } else if has(&["no audio gamp can read"]) {
        "no audio found"
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::{safe, shown, why, why_io};

    #[test]
    fn a_failed_save_says_what_and_why_without_its_text() {
        use std::io::{Error, ErrorKind};
        assert_eq!(why_io("playlist", &Error::new(ErrorKind::PermissionDenied, "/Users/ann/Wish.m3u8")), "playlist: PermissionDenied");
        #[cfg(unix)]
        assert_eq!(why_io("session", &Error::from_raw_os_error(28)), "session: StorageFull, os error 28");
    }

    #[test]
    fn reasons_are_gamps_own_words() {
        assert_eq!(why("io error: No such file or directory (os error 2)", None), "not found");
        assert_eq!(why("Permission denied (os error 13)", Some("mp3")), "no access: mp3");
        assert_eq!(why("unsupported feature: core (probe): no suitable format reader found", Some("wma")), "unsupported format: wma");
        assert_eq!(why("malformed stream: invalid frame", Some("flac")), "damaged file: flac");
        assert_eq!(why("error sending request: operation timed out", None), "network");
        assert_eq!(why("Wish You Were Here", Some("Wish You Were Here")), "other");
        // An empty file, or one that isn't music (gamp-audio's words).
        assert_eq!(why("this file is empty", Some("mp3")), "empty file: mp3");
        assert_eq!(why("no audio Gamp can read in this file", Some("mp3")), "no audio found: mp3");
        // Windows wordings.
        assert_eq!(why("The system cannot find the path specified. (os error 3)", Some("mp3")), "not found: mp3");
        assert_eq!(why("The process cannot access the file because it is being used by another process. (os error 32)", Some("mp3")), "file in use: mp3");
        // A disk or network share that stopped answering.
        assert_eq!(why("Input/output error (os error 5)", Some("mp3")), "drive can't be read: mp3");
        assert_eq!(shown("Input/output error (os error 5)".into()), "the disk or network drive can't be read");
        assert_eq!(shown("malformed stream: x".into()), "malformed stream: x");
        // Gamp's own words for servers and stations.
        assert_eq!(why("Can't reach Podcasts: it took too long to answer", Some("mp3")), "network: mp3");
        assert_eq!(why("Can't reach T: nothing answered at that address", Some("mp3")), "network: mp3");
        assert_eq!(why("Home couldn't play this: it answered 500 Internal Server Error", Some("mp3")), "network: mp3");
        assert_eq!(why("The station said: ICY 503", None), "network");
        assert_eq!(why("Home couldn't play this: the track is gone", Some("mp3")), "not found: mp3");
        assert_eq!(why("Home couldn't play this: it refused (sign in again in Settings)", Some("mp3")), "no access: mp3");
        assert_eq!(why("couldn't be opened", Some("mp3")), "couldn't be opened: mp3");
        // Still unknown: the OS error number goes, the words don't.
        assert_eq!(why("The cloud file provider is not running. (os error 362)", Some("mp3")), "other (os error 362): mp3");
        // A type that isn't a known word (a made-up extension, part of a name) isn't sent.
        assert_eq!(why("unsupported feature", Some("ann's mix")), "unsupported format");
    }

    #[test]
    fn reports_carry_nothing_from_outside_gamp() {
        // Gamp's own wording goes, unfilled.
        assert_eq!(safe("CAN'T PLAY: {}").as_deref(), Some("CAN'T PLAY: {}"));
        // Filled in, or from a server: not sent.
        for leak in [
            "CAN'T PLAY: Wish You Were Here",
            "Can't reach Home Server: timed out",
            "No such file: /Users/ann/Music/Pink Floyd/Wish You Were Here.mp3",
            r"denied C:\Users\bob\x and me@mail.com, nas.local:5000",
            "CAN'T REACH http://192.168.1.5:32400/library (timed out)",
        ] {
            assert_eq!(safe(leak), None, "{leak}");
        }
        // A crash: only the place in Gamp's source, on any system.
        assert_eq!(safe("CAN'T GO ON (CRASHED LAST TIME): panicked at apps/gamp/src/app.rs:12:5: no file /Users/ann/Song.mp3").as_deref(), Some("Crashed at apps/gamp/src/app.rs:12:5"));
        assert_eq!(safe(r"CAN'T GO ON (CRASHED LAST TIME): panicked at apps\gamp\src\app.rs:12:5: x").as_deref(), Some("Crashed at apps/gamp/src/app.rs:12:5"));
        // In a library: the library's own folder, not the home folder above it.
        assert_eq!(
            safe("CAN'T GO ON (CRASHED LAST TIME): panicked at /home/ann/.cargo/registry/src/index.crates.io-6f17d22bba15001f/wgpu-24.0.1/src/backend/wgpu_core.rs:1:1: ann@mail.com").as_deref(),
            Some("Crashed at wgpu-24.0.1/src/backend/wgpu_core.rs:1:1")
        );
        assert_eq!(safe("CAN'T GO ON (CRASHED LAST TIME): panicked at /rustc/90b35a6239c3d8bdabc530a6a0816f7ff89a0aaf/library/core/src/slice/mod.rs:9:5: x").as_deref(), Some("Crashed at library/core/src/slice/mod.rs:9:5"));
        assert_eq!(safe("CAN'T GO ON (CRASHED LAST TIME): panicked at /Users/ann/.cargo/registry/src/x/lib.rs:1:1: ann@mail.com").as_deref(), Some("Crashed at an unknown place"));
        assert_eq!(safe("CAN'T GO ON (CRASHED LAST TIME): panicked at /home/ann/my-src/src/x.rs:1:1: x").as_deref(), Some("Crashed at an unknown place"));
    }
}
