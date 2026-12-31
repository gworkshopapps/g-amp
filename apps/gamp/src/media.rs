//! Media keys and the system's Now Playing (Control Center and AirPods on
//! macOS, the media overlay on Windows, MPRIS on Linux).

use std::sync::mpsc;
use std::time::Duration;

use raw_window_handle::HasWindowHandle;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};

use crate::app::{App, Kind};

pub struct Media {
    controls: MediaControls,
    rx: mpsc::Receiver<MediaControlEvent>,
    shown: (String, u8),
}

impl Media {
    /// The song, for the system's Now Playing.
    fn tell(&mut self, e: &crate::playlist::Entry, cover: Option<&str>) {
        let _ = self.controls.set_metadata(MediaMetadata {
            title: Some(&e.title),
            artist: (!e.artist.is_empty()).then_some(e.artist.as_str()),
            album: None,
            duration: e.duration.and_then(|d| Duration::try_from_secs_f64(d).ok()),
            cover_url: cover,
        });
    }

    pub fn start(window: Option<&winit::window::Window>) -> Option<Media> {
        #[allow(unused_mut)]
        let mut hwnd = None;
        #[cfg(windows)]
        if let Some(w) = window {
            if let Ok(h) = w.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(h) = h.as_raw() {
                    hwnd = Some(h.hwnd.get() as *mut std::ffi::c_void);
                }
            }
        }
        let _ = window.map(|w| w.window_handle().is_ok());
        let config = PlatformConfig { display_name: "Gamp", dbus_name: "co.fillinthe.gamp", hwnd };
        let mut controls = match MediaControls::new(config) {
            Ok(c) => c,
            Err(e) => {
                log::info!("media keys unavailable: {e:?}");
                return None;
            }
        };
        let (tx, rx) = mpsc::channel();
        if let Err(e) = controls.attach(move |e| {
            let _ = tx.send(e);
            crate::backend::wake();
        }) {
            log::info!("media keys unavailable: {e:?}");
            return None;
        }
        Some(Media { controls, rx, shown: (String::new(), 255) })
    }
}

impl App {
    /// Handles media keys and keeps Now Playing up to date.
    pub fn media_tick(&mut self) {
        let Some(m) = self.media.as_mut() else { return };
        let events: Vec<MediaControlEvent> = m.rx.try_iter().collect();
        for e in events {
            match e {
                // (Stopped, there may be no track loaded: that's Play's work.)
                MediaControlEvent::Play if self.player.status().state == gamp_audio::State::Stopped && !self.playlist.entries.is_empty() => self.play(),
                MediaControlEvent::Play => self.player.play(),
                MediaControlEvent::Pause => self.player.pause(),
                MediaControlEvent::Toggle => self.media_toggle(),
                MediaControlEvent::Next => self.menu_action("play:next", None),
                MediaControlEvent::Previous => self.menu_action("play:prev", None),
                MediaControlEvent::Stop => self.stop(),
                MediaControlEvent::Seek(SeekDirection::Forward) => self.menu_action("play:fwd", None),
                MediaControlEvent::Seek(SeekDirection::Backward) => self.menu_action("play:back", None),
                MediaControlEvent::SeekBy(dir, d) => {
                    let s = d.as_secs_f64() * if matches!(dir, SeekDirection::Forward) { 1.0 } else { -1.0 };
                    self.seek_by(s);
                }
                MediaControlEvent::SetPosition(MediaPosition(p)) => self.seek(p.as_secs_f64()),
                MediaControlEvent::SetVolume(v) => self.set_volume(v as f32, false),
                MediaControlEvent::Raise => {
                    if let Some(w) = self.win(Kind::Main).and_then(|w| w.window.clone()) {
                        w.focus_window();
                    }
                }
                _ => {}
            }
        }
        let Some(m) = self.media.as_mut() else { return };
        let mut look_for_cover = None;
        let entry = self.playlist.current().cloned();
        let title = entry.as_ref().map(|e| e.display()).unwrap_or_default();
        let state = self.main.state as u8;
        // Metadata when the song changes; position now and then.
        if m.shown.0 != title {
            if let Some(e) = &entry {
                m.tell(e, None);
                look_for_cover = Some(e.clone());
            }
        }
        if m.shown != (title.clone(), state) || self.main.state == gamp_ui::main_window::PlayState::Playing && self.media_at.elapsed() > Duration::from_secs(5) {
            let progress = Some(MediaPosition(Duration::try_from_secs_f64(self.main.elapsed).unwrap_or_default()));
            let playback = match self.main.state {
                gamp_ui::main_window::PlayState::Playing => MediaPlayback::Playing { progress },
                gamp_ui::main_window::PlayState::Paused => MediaPlayback::Paused { progress },
                gamp_ui::main_window::PlayState::Stopped => MediaPlayback::Stopped,
            };
            let _ = m.controls.set_playback(playback);
            m.shown = (title, state);
            self.media_at = std::time::Instant::now();
        }
        // Read from the song: beside, it may be on a drive that sleeps.
        if let Some(e) = look_for_cover {
            let song = e.clone();
            self.beside(Duration::ZERO, move || cover(&song), move |app, cover| {
                let still = app.playlist.current().is_some_and(|now| now.key() == e.key());
                if let (Some(m), Some(c), true) = (app.media.as_mut(), cover, still) {
                    m.tell(&e, Some(&c));
                }
            });
        }
    }

    fn media_toggle(&mut self) {
        match self.player.status().state {
            gamp_audio::State::Playing => self.player.pause(),
            gamp_audio::State::Paused => self.player.play(),
            gamp_audio::State::Stopped => self.menu_action("play:play", None),
        }
    }
}

/// The cover for Now Playing, as a file:// address: the file's own
/// picture (saved once to the data folder), else a cover.jpg-style file
/// beside it.
// ponytail: local files only; network tracks show none until their sources pass a cover along.
fn cover(e: &crate::playlist::Entry) -> Option<String> {
    cover_in(&crate::app::data_dir().join("covers"), e)
}

fn cover_in(dir: &std::path::Path, e: &crate::playlist::Entry) -> Option<String> {
    use lofty::prelude::*;
    if e.url.is_some() || e.path.as_os_str().is_empty() {
        return None;
    }
    let name = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        e.path.hash(&mut h);
        // (Another cover put in since: another picture.)
        if let Ok(m) = std::fs::metadata(&e.path) {
            (m.len(), m.modified().ok()).hash(&mut h);
        }
        format!("{:016x}", h.finish())
    };
    for ext in ["jpg", "png"] {
        let p = dir.join(format!("{name}.{ext}"));
        if p.exists() {
            return Some(file_url(&p));
        }
    }
    let embedded = gamp_core::library::read_tags(&e.path).ok().and_then(|f| {
        let tag = f.primary_tag().or_else(|| f.first_tag())?;
        let pic = tag.pictures().iter().find(|p| p.pic_type() == lofty::picture::PictureType::CoverFront).or_else(|| tag.pictures().first())?;
        let ext = if pic.mime_type() == Some(&lofty::picture::MimeType::Png) { "png" } else { "jpg" };
        Some((pic.data().to_vec(), ext))
    });
    if let Some((data, ext)) = embedded {
        let _ = std::fs::create_dir_all(dir);
        // ponytail: the folder keeps every cover shown; pruned to the newest 200 here.
        prune(dir, 200);
        let p = dir.join(format!("{name}.{ext}"));
        if std::fs::write(&p, data).is_ok() {
            return Some(file_url(&p));
        }
    }
    let folder = e.path.parent()?;
    ["cover.jpg", "folder.jpg", "front.jpg", "cover.png", "folder.png", "albumart.jpg", "Cover.jpg", "Folder.jpg"].iter().map(|n| folder.join(n)).find(|p| p.exists()).map(|p| file_url(&p))
}

pub(crate) fn file_url(p: &std::path::Path) -> String {
    url_from_path(p)
}

fn url_from_path(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let s = if s.starts_with('/') { s } else { format!("/{s}") };
    format!("file://{}", urlencoding_path(&s))
}

fn urlencoding_path(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn prune(dir: &std::path::Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    if files.len() <= keep {
        return;
    }
    files.sort();
    for (_, p) in &files[..files.len() - keep] {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cover_addresses_are_file_urls() {
        assert_eq!(super::url_from_path(std::path::Path::new("/Users/a b/c#1.jpg")), "file:///Users/a%20b/c%231.jpg");
        assert_eq!(super::url_from_path(std::path::Path::new(r"C:\Music\x.png")), "file:///C:/Music/x.png");
    }

    /// A better cover put in by another program: Now Playing shows it.
    #[test]
    fn a_new_cover_replaces_the_old_one() {
        use lofty::{config::WriteOptions, picture::{MimeType, Picture, PictureType}, prelude::*, tag::{Tag, TagType}};
        let song = std::env::temp_dir().join(format!("gamp-cover-{}.wav", std::process::id()));
        let n = 16000u32;
        let mut b = [&b"RIFF"[..], &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &8000u32.to_le_bytes(), &16000u32.to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
        b.resize(44 + n as usize, 0);
        std::fs::write(&song, b).unwrap();
        let shown = |picture: &[u8]| {
            let mut t = Tag::new(TagType::Id3v2);
            t.push_picture(Picture::new_unchecked(PictureType::CoverFront, Some(MimeType::Jpeg), None, picture.to_vec()));
            std::thread::sleep(std::time::Duration::from_millis(30)); // (Linux counts file times in steps)
            t.save_to_path(&song, WriteOptions::default()).unwrap();
            let url = super::cover_in(&song.with_extension("covers"), &crate::playlist::Entry { path: song.clone(), ..Default::default() }).expect("a cover");
            std::fs::read(url.strip_prefix("file://").unwrap()).unwrap()
        };
        let (one, two) = (shown(b"first"), shown(b"second"));
        let _ = (std::fs::remove_file(&song), std::fs::remove_dir_all(song.with_extension("covers")));
        assert_eq!((one.as_slice(), two.as_slice()), (&b"first"[..], &b"second"[..]));
    }
}
