//! Audiobooks, podcasts and albums in one file: CUE sheets and chapters
//! become playlist rows (parts of the file), and long spoken things keep
//! their place between plays.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::playlist::Entry;

/// Files at least this long keep their place (a mix, a talk, a book).
const LONG: f64 = 20.0 * 60.0;

/// Playlist rows for a file: a CUE sheet's tracks, a book's chapters, or
/// the file as it is.
pub fn entries(path: &Path) -> Vec<Entry> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ext == "cue" {
        return cue(path);
    }
    let mut whole = Entry::read(path);
    let book = gamp_core::catalog::is_book(path, "");
    whole.spoken = book;
    // ponytail: chapters are only looked for in long files; a song never has them.
    if !(book || whole.duration.is_some_and(|d| d >= LONG)) || !matches!(ext.as_str(), "m4b" | "m4a" | "mp4" | "mp3") {
        return vec![whole];
    }
    let chapters = gamp_core::chapters::read(path);
    whole.spoken |= !chapters.is_empty();
    if chapters.len() < 2 {
        return vec![whole];
    }
    let book_title = if whole.artist.is_empty() { whole.title.clone() } else { format!("{} - {}", whole.artist, whole.title) };
    let file_end = whole.duration;
    chapters
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let end = chapters.get(i + 1).map(|n| n.start);
            let title = if c.title.trim().is_empty() { format!("{}", i + 1) } else { c.title.trim().to_owned() };
            Entry {
                path: path.to_path_buf(),
                artist: book_title.clone(),
                title,
                duration: end.or(file_end).map(|e| (e - c.start).max(0.0)),
                start: c.start,
                end,
                spoken: true,
                ..Default::default()
            }
        })
        .collect()
}

/// A CUE sheet's tracks, each a part of its file.
fn cue(path: &Path) -> Vec<Entry> {
    let Ok(tracks) = gamp_core::cue::read(path) else { return Vec::new() };
    let mut lengths: HashMap<PathBuf, Option<f64>> = HashMap::new();
    tracks
        .into_iter()
        .filter(|t| t.file.exists())
        .map(|t| {
            let file_len = *lengths.entry(t.file.clone()).or_insert_with(|| Entry::read(&t.file).duration);
            Entry {
                duration: t.end.or(file_len).map(|e| (e - t.start).max(0.0)),
                path: t.file,
                artist: t.performer,
                title: t.title,
                start: t.start,
                end: t.end,
                ..Default::default()
            }
        })
        .collect()
}

/// A podcast episode (or a pasted link to an audio file).
pub fn spoken_url(url: &str) -> bool {
    url.contains("/podcasts/")
}

/// Whether a file keeps its place when played again.
/// A CUE track is a song: its album file doesn't.
pub fn keeps_place(e: &Entry, file_len: Option<f64>) -> bool {
    let whole = e.start == 0.0 && e.end.is_none();
    !e.live && (e.spoken || whole && file_len.or(e.duration).is_some_and(|d| d >= LONG))
}

/// Where long things were left, and the ones heard to the end.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Places {
    places: HashMap<String, f64>,
    played: HashSet<String>,
    #[serde(skip)]
    file: PathBuf,
    #[serde(skip)]
    changed: bool,
}

impl Places {
    pub fn load(dir: &Path) -> Places {
        let file = dir.join("places.json");
        let mut p: Places = gamp_core::store::read_kept(&file).unwrap_or_default();
        p.file = file;
        p
    }

    pub fn save(&mut self) {
        if std::mem::take(&mut self.changed) {
            if let Ok(b) = serde_json::to_vec(self) {
                if let Err(e) = gamp_core::store::write_beside(&self.file, &b, false) {
                    log::warn!("places not saved: {e}");
                    self.changed = true; // tried again with the next one
                }
            }
        }
    }

    pub fn place(&self, key: &str) -> Option<f64> {
        self.places.get(key).copied()
    }

    /// Kept to the second: a place moves on every few seconds of listening.
    pub fn remember(&mut self, key: &str, secs: f64) {
        let secs = secs.floor();
        if secs < 30.0 {
            return;
        }
        if self.places.insert(key.to_owned(), secs) != Some(secs) {
            self.changed = true;
        }
        // ponytail: capped by dropping arbitrary old places; a dated list if 500 ever fills.
        if self.places.len() > 500 {
            if let Some(k) = self.places.keys().find(|k| *k != key).cloned() {
                self.places.remove(&k);
            }
        }
    }

    /// Heard to the end: its place goes, and it's marked played.
    pub fn finished(&mut self, key: &str) {
        let had = self.places.remove(key).is_some();
        if self.played.insert(key.to_owned()) || had {
            self.changed = true;
        }
        if self.played.len() > 5000 {
            if let Some(k) = self.played.iter().find(|k| *k != key).cloned() {
                self.played.remove(&k);
            }
        }
    }

    pub fn is_played(&self, key: &str) -> bool {
        self.played.contains(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_kept_and_cleared_when_finished() {
        let dir = std::env::temp_dir().join(format!("gamp-places-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Places::load(&dir);
        p.remember("a", 12.0);
        assert_eq!(p.place("a"), None, "too early to keep");
        p.remember("a", 95.6);
        p.save();
        let mut p = Places::load(&dir);
        assert_eq!(p.place("a"), Some(95.0));
        p.finished("a");
        p.save();
        let p = Places::load(&dir);
        assert_eq!(p.place("a"), None);
        assert!(p.is_played("a"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parts_of_a_file_run_into_each_other() {
        let a = Entry { path: "/x.flac".into(), start: 0.0, end: Some(100.0), ..Default::default() };
        let b = Entry { path: "/x.flac".into(), start: 100.0, end: None, ..Default::default() };
        let other = Entry { path: "/y.flac".into(), start: 100.0, ..Default::default() };
        assert!(a.runs_into(&b));
        assert!(!b.runs_into(&a));
        assert!(!a.runs_into(&other));
        assert_ne!(a.key(), b.key());
        assert_eq!(a.file_key(), b.file_key());
        // An album in one long file: its tracks don't keep a place; a book's chapters do.
        assert!(!keeps_place(&a, Some(3600.0)));
        assert!(keeps_place(&Entry { spoken: true, ..a.clone() }, Some(3600.0)));
        assert!(keeps_place(&Entry { path: "/mix.mp3".into(), ..Default::default() }, Some(3600.0)));
    }
}
