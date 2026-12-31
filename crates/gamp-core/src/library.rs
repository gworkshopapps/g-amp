// "Ask, and it shall be given you; seek, and ye shall find; knock, and it shall be opened unto you:" Matthew 7:7 (KJV)
//! The local library: every audio file under the configured folders,
//! including network shares (mounted under /Volumes on macOS, mapped drives
//! or \\server\share paths on Windows). Tags are read once and kept in
//! library.json; a rescan re-reads only files whose size or time changed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use lofty::prelude::*;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::store;

pub const AUDIO_TYPES: &[(&str, &str)] = &[
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("m4b", "audio/mp4"),
    ("aac", "audio/aac"),
    ("mp4", "audio/mp4"),
    ("flac", "audio/flac"),
    ("wav", "audio/wav"),
    ("aif", "audio/aiff"),
    ("aiff", "audio/aiff"),
    ("ogg", "audio/ogg"),
    ("oga", "audio/ogg"),
    ("opus", "audio/ogg"),
    ("webm", "audio/webm"),
    ("mka", "audio/x-matroska"),
    ("caf", "audio/x-caf"),
    ("wv", "audio/x-wavpack"),
];

/// Folders that NAS boxes and operating systems fill with things that are
/// not music (Synology's thumbnails and recycle bin among them).
pub(crate) const SKIP_DIRS: &[&str] = &[
    "@eaDir",
    "@Recycle",
    "@Recently-Snapshot",
    "#recycle",
    "#snapshot",
    ".AppleDouble",
    ".Trashes",
    ".Spotlight-V100",
    ".fseventsd",
    "$RECYCLE.BIN",
    "System Volume Information",
    "node_modules",
];

pub fn mime_for(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    AUDIO_TYPES.iter().find(|(e, _)| *e == ext).map(|(_, m)| *m).unwrap_or("application/octet-stream")
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: String,
    #[serde(with = "store::paths::one")]
    pub path: PathBuf,
    pub size: u64,
    pub mtime: f64,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// 0: none said. None: read by an older Gamp, which didn't look; read once more.
    #[serde(default)]
    pub disc: Option<u32>,
    pub track_no: Option<u32>,
    pub year: Option<u32>,
    pub genre: String,
    pub duration: Option<u32>,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub scanning: bool,
    pub scanned: u64,
    pub found: u64,
    pub errors: u64,
    pub finished_at: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    finished_at: Option<u64>,
    tracks: Vec<Track>,
}

struct State {
    tracks: HashMap<String, Track>,
    status: Status,
}

static STATE: OnceLock<Arc<Mutex<State>>> = OnceLock::new();

async fn state() -> Arc<Mutex<State>> {
    if let Some(s) = STATE.get() {
        return s.clone();
    }
    let saved = store::read_json::<Saved>("library.json").await.unwrap_or_default();
    let status = Status { found: saved.tracks.len() as u64, finished_at: saved.finished_at, ..Default::default() };
    let tracks = saved.tracks.into_iter().map(|t| (t.id.clone(), t)).collect();
    let _ = STATE.set(Arc::new(Mutex::new(State { tracks, status })));
    STATE.get().unwrap().clone()
}

pub fn id_for(path: &Path) -> String {
    let digest = Sha1::digest(store::paths::text(path).as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

pub async fn list() -> Vec<Track> {
    state().await.lock().unwrap().tracks.values().cloned().collect()
}

pub async fn get(id: &str) -> Option<Track> {
    state().await.lock().unwrap().tracks.get(id).cloned()
}

/// The file behind a song of the library, when that has been read.
pub fn path_of(id: &str) -> Option<PathBuf> {
    STATE.get()?.lock().unwrap().tracks.get(id).map(|t| t.path.clone())
}

pub async fn status() -> Status {
    state().await.lock().unwrap().status.clone()
}

async fn persist(state: &Arc<Mutex<State>>) {
    let saved = {
        let s = state.lock().unwrap();
        Saved { finished_at: s.status.finished_at.clone(), tracks: s.tracks.values().cloned().collect() }
    };
    if let Err(e) = store::write_json("library.json", &saved, false).await {
        log::warn!("could not save the library: {e}");
    }
}

pub async fn rescan() -> Status {
    let st = state().await;
    {
        let mut s = st.lock().unwrap();
        if s.status.scanning {
            return s.status.clone();
        }
        s.status.scanning = true;
        s.status.scanned = 0;
        s.status.errors = 0;
    }
    let st2 = st.clone();
    tokio::spawn(async move {
        loop {
            let folders = store::config().await.folders;
            let (st3, scanned) = (st2.clone(), folders.clone());
            let mut work = tokio::task::spawn_blocking(move || scan(&st3, &folders));
            // Kept as it goes: a first look through a NAS takes hours, and Gamp may be closed.
            let result = loop {
                tokio::select! {
                    r = &mut work => break r,
                    _ = tokio::time::sleep(std::time::Duration::from_millis(if cfg!(test) { 100 } else { 60_000 })) => persist(&st2).await,
                }
            };
            if let Err(e) = result {
                log::error!("scan failed: {e}");
            }
            {
                let mut s = st2.lock().unwrap();
                s.status.scanning = false;
                s.status.found = s.tracks.len() as u64;
                s.status.finished_at = Some(now_ms());
            }
            persist(&st2).await;
            // Folders added or removed meanwhile were turned away: their turn.
            if store::config().await.folders == scanned {
                break;
            }
            let mut s = st2.lock().unwrap();
            if std::mem::replace(&mut s.status.scanning, true) {
                break; // Another scan began, with the new folders.
            }
            (s.status.scanned, s.status.errors) = (0, 0);
        }
    });
    st.lock().unwrap().status.clone()
}

/// Milliseconds since the epoch, as the page's Date() takes them.
fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn is_audio(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    AUDIO_TYPES.iter().any(|(e, _)| *e == ext)
}

/// A file's tags. lofty panics on some damaged files (0.22: an Opus header
/// that claims no channels): that file has no tags, and Gamp goes on.
pub fn read_tags(path: &Path) -> Result<lofty::file::TaggedFile, String> {
    match std::panic::catch_unwind(|| lofty::read_from_path(path)) {
        Ok(r) => r.map_err(|e| e.to_string()),
        Err(_) => Err("damaged file".into()),
    }
}

fn read_track(path: &Path, size: u64, mtime: f64) -> (Track, bool) {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut t = Track {
        id: id_for(path),
        path: path.to_path_buf(),
        size,
        mtime,
        title: stem,
        artist: String::new(),
        album: String::new(),
        disc: Some(0),
        track_no: None,
        year: None,
        genre: String::new(),
        duration: None,
    };
    match read_tags(path) {
        Ok(file) => {
            let secs = file.properties().duration().as_secs_f64();
            if secs > 0.0 {
                t.duration = Some(secs.round() as u32);
            }
            if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
                if let Some(v) = tag.title().filter(|v| !v.trim().is_empty()) {
                    t.title = v.into_owned();
                }
                t.artist = tag.artist().map(|v| v.into_owned()).unwrap_or_default();
                if t.artist.is_empty() {
                    t.artist = tag.get_string(&lofty::tag::ItemKey::AlbumArtist).unwrap_or_default().to_owned();
                }
                t.album = tag.album().map(|v| v.into_owned()).unwrap_or_default();
                t.genre = tag.genre().map(|v| v.into_owned()).unwrap_or_default();
                t.disc = Some(tag.disk().unwrap_or(0));
                t.track_no = tag.track();
                t.year = tag.year();
            }
            (t, true)
        }
        Err(_) => (t, false),
    }
}

/// A file or folder the system hides (.Trashes, ._x.mp3); not an album
/// called "...And Justice for All".
pub fn hidden(name: &str) -> bool {
    name.starts_with('.') && (name == ".." || !name.starts_with(".."))
}

fn scan(state: &Arc<Mutex<State>>, folders: &[PathBuf]) {
    let mut seen = HashSet::new();
    let mut unread: Vec<PathBuf> = Vec::new();
    for folder in folders {
        let walker = walkdir::WalkDir::new(folder).follow_links(true).into_iter().filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            e.depth() == 0 || !(hidden(&name) || SKIP_DIRS.contains(&name.as_ref()))
        });
        for entry in walker {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    state.lock().unwrap().status.errors += 1;
                    unread.extend(e.path().map(Path::to_path_buf));
                    continue;
                }
            };
            if !entry.file_type().is_file() || !is_audio(entry.path()) {
                continue;
            }
            let path = entry.path();
            let id = id_for(path);
            seen.insert(id.clone());
            let Ok(meta) = entry.metadata() else { continue };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as f64)
                .unwrap_or(0.0);
            let (same, unchanged) = {
                let s = state.lock().unwrap();
                let same = s.tracks.get(&id).filter(|t| t.size == meta.len() && t.mtime == mtime);
                (same.is_some(), same.is_some_and(|t| t.disc.is_some()))
            };
            let mut s = if unchanged {
                state.lock().unwrap()
            } else {
                let (mut track, ok) = read_track(path, meta.len(), mtime);
                let mut s = state.lock().unwrap();
                if !ok {
                    s.status.errors += 1;
                    track.mtime = -1.0; // (a network drive's bad moment, maybe: read again at the next scan)
                }
                // What is known of it is worth more than a file name.
                if ok || !same {
                    s.tracks.insert(id, track);
                }
                s
            };
            s.status.scanned += 1;
            s.status.found = s.tracks.len() as u64;
        }
    }
    // Forget files that are gone, but only under folders that answered: a
    // share that is not mounted right now (its folder missing, or there but
    // empty) must not empty the library, nor one that can't be read.
    unread.extend(folders.iter().filter(|f| std::fs::read_dir(f).map_or(true, |mut d| d.next().is_none())).cloned());
    let mut s = state.lock().unwrap();
    s.tracks.retain(|id, t| {
        let configured = folders.iter().any(|f| t.path.starts_with(f));
        configured && (seen.contains(id) || unread.iter().any(|f| t.path.starts_with(f)))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_file_does_not_end_the_scan() {
        // An Ogg page holding an Opus header with 0 channels.
        let page = |flags: u8, seq: u8, body: &[u8]| [&b"OggS\0"[..], &[flags], &[0; 8], &[1, 0, 0, 0, seq, 0, 0, 0], &[0; 4], &[1, body.len() as u8], body].concat();
        let file = [page(2, 0, b"OpusHead\x01\x00\0\0\x80\xbb\0\0\0\0\0"), page(0, 1, b"OpusTags\0\0\0\0\0\0\0\0"), page(4, 2, &[0; 20])].concat();
        let dir = std::env::temp_dir().join(format!("gamp-scan-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.opus"), &file).unwrap();
        std::fs::write(dir.join("b.mp3"), b"x").unwrap();
        assert!(std::panic::catch_unwind(|| lofty::read_from_path(dir.join("a.opus")).is_ok()).is_err(), "lofty is fixed: read_tags can go");
        let st = Arc::new(Mutex::new(State { tracks: HashMap::new(), status: Status::default() }));
        scan(&st, std::slice::from_ref(&dir));
        assert_eq!(st.lock().unwrap().tracks.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_share_that_is_not_there_keeps_its_tracks() {
        let root = std::env::temp_dir().join(format!("gamp-scan-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        for d in [&a, &b] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("1.mp3"), b"x").unwrap();
            std::fs::write(d.join("2.mp3"), b"x").unwrap();
        }
        let st = Arc::new(Mutex::new(State { tracks: HashMap::new(), status: Status::default() }));
        let count = || st.lock().unwrap().tracks.len();
        let folders = [a.clone(), b.clone()];
        scan(&st, &folders);
        assert_eq!(count(), 4);
        // Not mounted: the folder is there, empty; or it's gone.
        std::fs::remove_file(a.join("1.mp3")).unwrap();
        std::fs::remove_file(a.join("2.mp3")).unwrap();
        scan(&st, &folders);
        assert_eq!(count(), 4);
        std::fs::remove_dir(&a).unwrap();
        scan(&st, &folders);
        assert_eq!(count(), 4);
        // A deleted file is forgotten, and so is a folder taken off the list.
        std::fs::remove_file(b.join("1.mp3")).unwrap();
        scan(&st, &folders);
        assert_eq!(count(), 3);
        scan(&st, &[b.clone()]);
        assert_eq!(count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod dot_tests {
    use super::*;

    #[test]
    fn an_album_that_begins_with_dots_is_in_the_library() {
        let root = std::env::temp_dir().join(format!("gamp-round3-dots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (dir, song) in [("...And Justice for All", "Blackened.mp3"), ("Singles", "...Baby One More Time.mp3"), ("Singles", "Plain.mp3"), (".hidden", "x.mp3")] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join(song), b"x").unwrap();
        }
        let st = Arc::new(Mutex::new(State { tracks: HashMap::new(), status: Status::default() }));
        scan(&st, std::slice::from_ref(&root));
        let mut found: Vec<String> = st.lock().unwrap().tracks.values().map(|t| t.path.strip_prefix(&root).unwrap().to_string_lossy().into_owned()).collect();
        found.sort();
        let errors = st.lock().unwrap().status.errors;
        let _ = std::fs::remove_dir_all(&root);
        let has = |s: &str| found.iter().any(|f| f.ends_with(s));
        assert!(has("Plain.mp3"), "the scan itself works");
        assert!(has("Blackened.mp3") && has("...Baby One More Time.mp3"), "in the library: {found:?}, errors said: {errors}");
    }
}

#[cfg(all(test, unix))]
#[path = "scan_tests.rs"]
mod scan_tests;
