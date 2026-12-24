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
    let bytes = tokio::fs::read(data_dir().join(name)).await.ok()?;
    serde_json::from_slice(&bytes).ok()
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
        f.sync_all().await?;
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
