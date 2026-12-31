//! Gamp's core: every music source (folders and network drives, Plex,
//! Jellyfin, Subsonic, Synology, WebDAV, DLNA, Dropbox, radio, podcasts,
//! the Internet Archive, SoundCloud, Spotify), the folder library, the
//! settings store, and the local server the iPhone app's page runs on.
//! No UI here: the native desktop app and the iPhone app both build on it.

pub mod catalog;
pub mod chapters;
pub mod cloud;
pub mod discord;
pub mod cue;
pub mod favorites;
pub mod http;
pub mod library;
pub mod scrobble;
pub mod server;
pub mod skin_museum;
pub mod shell;
pub mod soundcloud;
pub mod soundcloud_web;
pub mod sources;
pub mod spotify;
pub mod store;
pub mod vault;

use std::path::PathBuf;

/// Fixed, because SoundCloud matches the sign-in callback address exactly.
pub const PORT: u16 = 8742;

pub fn port() -> u16 {
    std::env::var("WINAMP_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT)
}

const PORT_FILE: &str = "port";

/// Where the Gamp with this data folder answers, if it is open.
pub fn open_port(data: &std::path::Path) -> u16 {
    let noted = || std::fs::read_to_string(data.join(PORT_FILE)).ok()?.trim().parse().ok();
    if std::env::var_os("WINAMP_PORT").is_some() { port() } else { noted().unwrap_or_else(port) }
}

/// Opens the data folder, starts the local server (with `page` serving
/// everything that isn't an API route) and rescans the library. `any`: on
/// whatever port is free when somebody else has `port`; its number is kept in
/// the data folder, for `gamp <command>` and the next start (see `open_port`).
pub async fn start_server(data: PathBuf, documents: Option<PathBuf>, page: axum::Router, port: u16, any: bool) -> anyhow::Result<u16> {
    store::init(data, documents);
    // Sign-ins Gamp no longer has (0.3.0's own-app Spotify library and
    // SoundCloud API keys): their refresh tokens shouldn't linger.
    for old in ["spotify-library-tokens.json", "soundcloud-tokens.json"] {
        let _ = std::fs::remove_file(store::data_dir().join(old));
    }
    // Sign-ins saved before there was a vault.
    tokio::spawn(async {
        sources::keep_safe().await;
        spotify::keep_safe().await;
    });
    let listener = match server::serve(port).await {
        Err(e) if any => {
            log::warn!("port {port} is taken ({e}): on another one");
            server::serve(0).await?
        }
        l => l.map_err(|e| anyhow::anyhow!("Port {port} is already in use ({e}). Is Gamp already open?"))?,
    };
    let given = port;
    let port = listener.local_addr()?.port();
    let note = store::data_dir().join(PORT_FILE);
    let _ = if port == given { std::fs::remove_file(&note) } else { std::fs::write(&note, port.to_string()) };
    spotify::set_app_origin(format!("http://{}:{port}", server::HOST));
    // Pick up music added since last time. Unchanged files are skipped,
    // so this is cheap.
    tokio::spawn(async {
        if !store::config().await.folders.is_empty() {
            library::rescan().await;
        }
    });
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, server::router(port, page)).await {
            log::error!("server stopped: {e}");
        }
    });
    Ok(port)
}

/// The app used to be called Winamp Hub; bring its settings, sign-ins and
/// library along the first time Gamp starts.
pub fn adopt_old_data(data: &std::path::Path) {
    let Some(old) = data.parent().map(|p| p.join("rocks.winamphub.player")) else { return };
    // Given up the last time for want of room: Gamp has made its own folder since.
    let again = data.with_extension("again");
    if data.exists() && !again.exists() || !old.is_dir() {
        return;
    }
    /// What can't be copied is passed over, files (the settings) before folders (caches, skins).
    fn copy(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        let mut all: Vec<_> = std::fs::read_dir(from)?.flatten().map(|e| (e.file_type().is_ok_and(|t| t.is_dir()), e)).collect();
        all.sort_by_key(|(dir, e)| (*dir, e.file_name()));
        for (dir, e) in all {
            let target = to.join(e.file_name());
            let done = if dir { copy(&e.path(), &target) } else { std::fs::copy(e.path(), &target).map(drop) };
            if let Err(why) = done {
                if why.kind() == std::io::ErrorKind::StorageFull {
                    return Err(why); // no room now: all of it another time, not a part for good
                }
                log::warn!("couldn't bring over {}: {why}", e.file_name().to_string_lossy());
                if !dir {
                    let _ = std::fs::remove_file(&target); // half of it is worse than none
                }
            }
        }
        Ok(())
    }
    /// Into what is there since, file by file.
    fn merge(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        let session = |p: &std::path::Path| std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<serde_json::Map<_, _>>(&b).ok());
        for e in std::fs::read_dir(from)?.flatten() {
            let target = to.join(e.file_name());
            if e.path().is_dir() && target.is_dir() {
                merge(&e.path(), &target)?;
            } else if !target.exists() {
                std::fs::rename(e.path(), target)?;
            } else if e.file_name() == "session.json" {
                // Written each time Gamp closes. No song in it: the old list goes in, the settings made since stay.
                let (Some(old), Some(mut new)) = (session(&e.path()), session(&target)) else { continue };
                if new.get("tracks").and_then(|t| t.as_array()).is_none_or(|t| t.is_empty()) {
                    new.extend(old.into_iter().filter(|(k, _)| matches!(k.as_str(), "tracks" | "current" | "position")));
                    store::write_beside(&target, &serde_json::to_vec(&new)?, false)?;
                }
            }
        }
        Ok(())
    }
    // Whole or not at all: cut off half way, the next start does it again.
    let new = data.with_extension("new");
    let _ = std::fs::remove_dir_all(&new);
    let done = copy(&old, &new).and_then(|_| {
        if !data.exists() {
            return std::fs::rename(&new, data);
        }
        // What is there since is newer, and stays.
        merge(&new, data)
    });
    let _ = std::fs::remove_dir_all(&new);
    let _ = match done {
        Ok(()) => std::fs::remove_file(&again),
        Err(e) => {
            log::warn!("couldn't bring over the old settings: {e}");
            std::fs::write(&again, "")
        }
    };
}

/// The old app's folder too, or the next start would bring it all back.
pub fn forget_old_data(data: &std::path::Path) {
    if let Some(old) = data.parent().map(|p| p.join("rocks.winamphub.player")) {
        let _ = std::fs::remove_dir_all(old);
    }
}

#[cfg(test)]
mod net_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod fix_tests;
#[cfg(all(test, unix))]
mod round2_tests;
#[cfg(all(test, unix))]
mod fix2_tests;
#[cfg(test)]
mod round3_tests;
