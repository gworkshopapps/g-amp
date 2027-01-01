//! Settings and small state files in the app's data folder, each replaced
//! atomically (written beside, then renamed) so a crash never leaves half.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::AsyncWriteExt;
use tokio::sync::RwLock;

static DATA: OnceLock<PathBuf> = OnceLock::new();
static DOCUMENTS: OnceLock<PathBuf> = OnceLock::new();

pub fn init(dir: PathBuf, documents: Option<PathBuf>) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::create_dir_all(dir.join("skins"));
    let _ = DATA.set(dir);
    if let Some(d) = documents {
        let _ = std::fs::create_dir_all(&d);
        let _ = DOCUMENTS.set(d);
    }
}

/// The user-visible documents folder, where it matters (iOS: the folder
/// the Files app shows for this app).
pub fn documents_dir() -> Option<&'static Path> {
    DOCUMENTS.get().map(PathBuf::as_path)
}

pub fn data_dir() -> &'static Path {
    DATA.get().expect("store::init runs first")
}

pub async fn read_json<T: DeserializeOwned>(name: &str) -> Option<T> {
    read_kept(&data_dir().join(name))
}

/// Reads a settings file. None when there is none; one that can't be read or
/// understood is moved aside as `….bad` first, because the next save would
/// put an almost empty one in its place.
pub fn read_kept<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let mut tries = 0;
    let why = loop {
        match std::fs::read(path) {
            Ok(b) => match serde_json::from_slice(&b) {
                Ok(v) => return Some(v),
                Err(e) => break e.to_string(),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            // Another program (a virus scanner, a backup) may hold it for a moment.
            Err(_) if tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => break e.to_string(),
        }
    };
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    log::warn!("{} can't be read ({why}); kept as {}", path.display(), Path::new(&bad).display());
    let _ = std::fs::rename(path, &bad);
    None
}

/// Waits until a file is on its disk. A Mac asks the drive itself to finish,
/// which many network drives don't know ("Operation not supported"): there it's
/// the plain `fsync`, or nothing could ever be saved on them. One that doesn't
/// know that either is taken at its word; a real error stays one.
pub fn on_disk(f: &std::fs::File) -> std::io::Result<()> {
    let done = f.sync_all();
    #[cfg(target_os = "macos")]
    if unknown(&done) {
        unsafe extern "C" {
            fn fsync(fd: std::ffi::c_int) -> std::ffi::c_int;
        }
        // SAFETY: a plain system call on a file that is open for as long as `f` is borrowed.
        let plain = if unsafe { fsync(std::os::fd::AsRawFd::as_raw_fd(f)) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) };
        return if unknown(&plain) { Ok(()) } else { plain };
    }
    done
}

/// EINVAL, ENOTTY, ENOTSUP, ENOSYS, EOPNOTSUPP, by number: Rust has no name for 45, the usual one.
#[cfg(target_os = "macos")]
fn unknown(r: &std::io::Result<()>) -> bool {
    r.as_ref().is_err_and(|e| matches!(e.raw_os_error(), Some(22 | 25 | 45 | 78 | 102)))
}

/// Writes a file beside the old one and then swaps them, so a full drive or a
/// crash in the middle leaves the old one as it was.
pub fn write_beside(path: &Path, bytes: &[u8], secret: bool) -> std::io::Result<()> {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    if secret {
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    }
    #[cfg(not(unix))]
    let _ = secret;
    let saved = o.open(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        on_disk(&f)
    });
    let saved = saved.and_then(|_| std::fs::rename(&tmp, path));
    if saved.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    saved
}

/// Paths in settings files. Linux allows file names that aren't valid text
/// (old collections have them), and one of those must not keep everything
/// else from being saved: it's written as a NUL, which no path has, and its bytes.
pub mod paths {
    use std::path::{Path, PathBuf};

    pub fn text(p: &Path) -> String {
        match p.to_str() {
            Some(s) => s.to_owned(),
            #[cfg(unix)]
            None => format!("\0{}", hex::encode(std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()))),
            #[cfg(not(unix))]
            None => p.to_string_lossy().into_owned(),
        }
    }

    pub fn path(s: &str) -> PathBuf {
        #[cfg(unix)]
        if let Some(b) = s.strip_prefix('\0').and_then(|h| hex::decode(h).ok()) {
            return PathBuf::from(<std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(b));
        }
        PathBuf::from(s)
    }

    /// For `#[serde(with)]`: one path, a path that may be missing, several.
    macro_rules! with {
        ($name:ident, $t:ty, $as:ty, $to:expr, $from:expr) => {
            pub mod $name {
                use super::*;
                pub fn serialize<S: serde::Serializer>(v: &$t, s: S) -> Result<S::Ok, S::Error> {
                    let to: fn(&$t) -> $as = $to;
                    serde::Serialize::serialize(&to(v), s)
                }
                pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<$t, D::Error> {
                    let from: fn($as) -> $t = $from;
                    <$as as serde::Deserialize>::deserialize(d).map(from)
                }
            }
        };
    }
    with!(one, PathBuf, String, |v| text(v), |s| path(&s));
    with!(opt, Option<PathBuf>, Option<String>, |v| v.as_deref().map(text), |s| s.as_deref().map(path));
    with!(many, Vec<PathBuf>, Vec<String>, |v| v.iter().map(|p| text(p)).collect(), |s| s.iter().map(|p| path(p)).collect());
}

pub async fn write_json<T: Serialize>(name: &str, value: &T, secret: bool) -> anyhow::Result<()> {
    let path = data_dir().join(name);
    // Its own name each time: two saves at once don't write into each other.
    static N: AtomicU64 = AtomicU64::new(0);
    let tmp = path.with_extension(format!("{}-{}.tmp", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let bytes = serde_json::to_vec_pretty(value)?;
    let saved = async {
        let mut f = create(&tmp, secret).await?;
        f.write_all(&bytes).await?;
        // On the disk before it takes the old one's place, so a power cut leaves one or the other.
        f.flush().await?;
        let f = f.into_std().await;
        tokio::task::spawn_blocking(move || on_disk(&f)).await??;
        tokio::fs::rename(&tmp, &path).await
    };
    if let Err(e) = saved.await {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(e.into());
    }
    Ok(())
}

/// A new file; a `secret` one is only yours to read from its first moment.
async fn create(path: &Path, secret: bool) -> std::io::Result<tokio::fs::File> {
    let mut o = tokio::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    if secret {
        o.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = secret;
    o.open(path).await
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(with = "paths::many")]
    pub folders: Vec<PathBuf>,
    /// Your SoundCloud profile link: its public likes and playlists show.
    pub soundcloud_profile: String,
    /// Its user id, found when it was saved (0: look it up).
    pub soundcloud_user: u64,
    /// Your Dropbox app's key (Dropbox gives every app its own).
    pub dropbox_key: String,
}

static CONFIG: OnceLock<RwLock<Config>> = OnceLock::new();

async fn cell() -> &'static RwLock<Config> {
    if let Some(c) = CONFIG.get() {
        return c;
    }
    let mut loaded = read_json::<Config>("config.json").await.unwrap_or_default();
    // On iOS the app can only read its own folder; start with it.
    if cfg!(target_os = "ios") && loaded.folders.is_empty() {
        if let Some(d) = documents_dir() {
            loaded.folders.push(d.to_path_buf());
        }
    }
    let _ = CONFIG.set(RwLock::new(loaded));
    CONFIG.get().unwrap()
}

pub async fn config() -> Config {
    cell().await.read().await.clone()
}

pub async fn save_config(next: Config) -> anyhow::Result<()> {
    write_json("config.json", &next, true).await?;
    *cell().await.write().await = next;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::Path;

    /// A settings file that is damaged stays to be repaired, instead of being
    /// written over with an almost empty one.
    #[test]
    fn a_damaged_file_is_kept() {
        let path = std::env::temp_dir().join(format!("gamp-damaged-{}.json", std::process::id()));
        std::fs::write(&path, b"[\"a\", \"b").unwrap();
        assert_eq!(super::read_kept::<Vec<String>>(&path), None);
        super::write_beside(&path, b"[\"c\"]", false).unwrap();
        assert_eq!(super::read_kept::<Vec<String>>(&path), Some(vec!["c".into()]));
        let bad = path.with_extension("json.bad");
        assert_eq!(std::fs::read(&bad).unwrap(), b"[\"a\", \"b");
        // Nothing there is nothing to keep.
        let _ = (std::fs::remove_file(&path), std::fs::remove_file(&bad));
        assert_eq!(super::read_kept::<Vec<String>>(&path), None);
        assert!(!bad.exists());
    }

    /// A drive that takes no more (here: a folder that can't be written in)
    /// leaves what was there.
    #[test]
    fn a_save_that_fails_leaves_the_old_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("gamp-full-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("places.json");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let r = super::write_beside(&path, b"new", false);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(r.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Run with GAMP_TEST_SHARE=<a mounted network share> it is the real thing: a
    /// Mac's `sync_all` fails on a Samba share.
    #[test]
    fn a_network_drive_takes_a_save() {
        let dir = std::env::var_os("GAMP_TEST_SHARE").map_or_else(std::env::temp_dir, Into::into);
        let path = dir.join(format!("gamp-share-{}.m3u8", std::process::id()));
        for text in [b"one", b"two"] {
            super::write_beside(&path, text, false).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), text);
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_drive_that_does_not_know_how_is_let_off() {
        let e = |n| super::unknown(&Err(std::io::Error::from_raw_os_error(n)));
        assert!(e(45) && e(102) && e(22));
        assert!(!e(28) && !e(5) && !e(13) && !super::unknown(&Ok(())), "a full disk, a broken one, no permission");
    }

    #[test]
    fn any_file_name_can_be_saved() {
        use super::paths::{path, text};
        use std::os::unix::ffi::OsStrExt;
        let odd = Path::new(std::ffi::OsStr::from_bytes(b"/m/caf\xe9.mp3"));
        assert_eq!(path(&text(odd)), odd);
        assert_eq!(text(Path::new("/m/café.mp3")), "/m/café.mp3");
        let c = super::Config { folders: vec![odd.into()], ..Default::default() };
        let back: super::Config = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        assert_eq!(back.folders, c.folders);
    }

    #[tokio::test]
    async fn a_secret_file_is_never_readable_by_others() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("gamp-secret-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let f = super::create(&path, true).await.unwrap();
        assert_eq!(f.metadata().await.unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_file(&path);
    }
}
