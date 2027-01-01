//! File Info (Alt+3, MISC › File info): a track's tags, which you can
//! edit and save for files, with its format, size, length and place.

use std::path::PathBuf;

use gamp_ui::info_window as iw;
use gamp_ui::library_window::{self as lw, Field, Hot};
use winit::keyboard::{Key, NamedKey};

use crate::app::{App, Kind, clock};
use crate::playlist::Entry;
use crate::tagedit::{self, Change};

/// The tags you can edit, in order.
const TAGS: [&str; 7] = ["Title", "Artist", "Album", "Year", "Track", "Genre", "Comment"];

#[derive(Default)]
pub struct InfoState {
    pub view: iw::View,
    pub hots: Vec<(Hot, lw::R)>,
    pub open: bool,
    /// The playlist entry shown, and its file when the tags can be saved.
    pub index: Option<usize>,
    pub path: Option<PathBuf>,
    /// The field being typed in.
    pub focus: Option<usize>,
    /// Counts what was shown: a file read late doesn't fill in another's box.
    pub shown: u64,
    /// The file shown (its fields may still be on their way).
    pub file: Option<PathBuf>,
    /// Tags on their way to a file, and those that follow (the newest for each file).
    pub saving: usize,
    pub writing: Option<PathBuf>,
    pub next: Vec<(PathBuf, Vec<String>, u64)>,
}

/// The editable tags, format rows and length for a file, from the file.
fn file_info(e: &Entry) -> (Vec<String>, Vec<(String, String)>, Option<f64>) {
    use lofty::prelude::*;
    let mut tags = vec![String::new(); TAGS.len()];
    let mut rows = Vec::new();
    let mut duration = e.duration;
    let Ok(file) = gamp_core::library::read_tags(&e.path) else {
        tags[0] = e.title.clone();
        tags[1] = e.artist.clone();
        return (tags, rows, duration);
    };
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        tags = shown(tag);
    }
    let p = file.properties();
    let d = p.duration().as_secs_f64();
    if d > 0.0 {
        duration = Some(d);
    }
    let kind = match file.file_type() {
        lofty::file::FileType::Mpeg => "MP3".to_owned(),
        lofty::file::FileType::Mp4 => "MP4/AAC".to_owned(),
        other => format!("{other:?}").to_uppercase(),
    };
    let mut format = vec![kind];
    if let Some(b) = p.audio_bitrate() {
        format.push(format!("{b} kbps"));
    }
    if let Some(r) = p.sample_rate() {
        format.push(format!("{} kHz", r as f32 / 1000.0));
    }
    if let Some(c) = p.channels() {
        format.push(match c {
            1 => gamp_ui::lang::t("mono").into(),
            2 => gamp_ui::lang::t("stereo").into(),
            n => gamp_ui::lang::tf("{} channels", &[&n]),
        });
    }
    if let Some(b) = p.bit_depth() {
        format.push(format!("{b}-bit"));
    }
    rows.push(("Format".to_owned(), format.join(", ")));
    if let Ok(m) = std::fs::metadata(&e.path) {
        let bytes = m.len();
        let size = if bytes >= 1 << 20 { format!("{:.1} MB", bytes as f64 / (1u64 << 20) as f64) } else { format!("{} KB", bytes / 1024) };
        rows.push(("Size".to_owned(), size));
    }
    (tags, rows, duration)
}

/// A tag as the box shows it (see `TAGS`).
fn shown(tag: &lofty::tag::Tag) -> Vec<String> {
    use lofty::prelude::*;
    let s = |v: Option<std::borrow::Cow<str>>| v.map(|v| v.trim().to_owned()).unwrap_or_default();
    let track = match (tag.track(), tag.track_total()) {
        (Some(t), Some(n)) => format!("{t}/{n}"),
        (Some(t), None) => t.to_string(),
        _ => String::new(),
    };
    // (iTunes keeps notes of its own as comments with a name.)
    let comment = tag.get_items(&lofty::tag::ItemKey::Comment).find(|i| i.description().is_empty()).and_then(|i| i.value().text()).map(Into::into);
    vec![s(tag.title()), s(tag.artist()), s(tag.album()), tag.year().map(|y| y.to_string()).unwrap_or_default(), track, s(tag.genre()), s(comment)]
}

/// Writes the fields that were changed to the file; emptied ones are removed.
/// The others stay as they are: a song can have more artists than the one shown.
fn save_tags(path: &std::path::Path, tags: &[String]) -> Result<(), String> {
    use lofty::config::WriteOptions;
    use lofty::prelude::*;
    use lofty::tag::{ItemKey, Tag};
    let mut file = gamp_core::library::read_tags(path)?;
    if file.primary_tag_mut().is_none() {
        let t = file.primary_tag_type();
        file.insert_tag(Tag::new(t));
    }
    let tag = file.primary_tag_mut().ok_or("no tag")?;
    let was = shown(tag);
    // (A year and a track number are numbers, or nothing.)
    let number = |i: usize, t: &str| match i {
        // A whole date typed there: its year.
        tagedit::YEAR => t.split(|c: char| !c.is_ascii_digit()).filter_map(|n| match n.len() {
            4 => Some(n),
            8 => n.get(..4), // 20010504
            _ => None,
        }).chain([t]).find_map(|n| n.parse::<u32>().ok()).map(|y| y.to_string()).unwrap_or_default(),
        tagedit::TRACK => tagedit::track_text(t),
        _ => t.to_owned(),
    };
    let mut changes: Vec<Change> = Vec::new();
    for (i, t) in tags.iter().enumerate().take(TAGS.len()) {
        let v = number(i, t.trim());
        if v.is_empty() && !t.trim().is_empty() {
            return Err(format!("{}?", t.trim())); // not a number: that's no wish to remove it
        }
        if v != was[i] {
            changes.push((i, v));
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    let mpeg = file.file_type() == lofty::file::FileType::Mpeg;
    let unsafe_ = || "this file can't be changed safely, so it stays as it is".to_owned();
    let before = tagedit::rest(path, &changes, mpeg).map_err(|e| e.to_string())?.ok_or_else(unsafe_)?;
    let good = |copy: &std::path::Path| {
        // Read back before it takes the song's place: what was asked for, all the
        // rest as it was, and the same music.
        let now = gamp_core::library::read_tags(copy)?;
        let now = now.primary_tag().map(shown).unwrap_or_else(|| vec![String::new(); TAGS.len()]);
        let asked = changes.iter().all(|(i, v)| now[*i] == *v);
        let kept = tagedit::rest(copy, &changes, mpeg).is_ok_and(|r| r.is_some_and(|r| r == before));
        if asked && kept && gamp_audio::decode::same_sound(path, copy).unwrap_or(false) { Ok(()) } else { Err(unsafe_()) }
    };
    let said = |e: &dyn std::fmt::Display| e.to_string();
    let change = |copy: &std::path::Path| {
        // Only these few bytes, where that can be done.
        if tagedit::write(path, copy, &changes, mpeg).map_err(|e| said(&e))? {
            return Ok(());
        }
        std::fs::copy(path, copy).map_err(|e| said(&e))?;
        // Else the tag is written anew: by the file's own kind, which knows it best.
        let mut open = std::fs::File::open(path).map_err(|e| said(&e))?;
        let how = lofty::config::ParseOptions::new();
        match file.file_type() {
            lofty::file::FileType::Vorbis => {
                let mut f = lofty::ogg::VorbisFile::read_from(&mut open, how).map_err(|e| said(&e))?;
                apply_first(f.vorbis_comments_mut(), &changes);
                f.save_to_path(copy, WriteOptions::default()).map_err(|e| said(&e))
            }
            lofty::file::FileType::Opus => {
                let mut f = lofty::ogg::OpusFile::read_from(&mut open, how).map_err(|e| said(&e))?;
                apply_first(f.vorbis_comments_mut(), &changes);
                f.save_to_path(copy, WriteOptions::default()).map_err(|e| said(&e))
            }
            _ => {
                let mut file = gamp_core::library::read_tags(path)?;
                if file.primary_tag_mut().is_none() {
                    let t = file.primary_tag_type();
                    file.insert_tag(Tag::new(t));
                }
                let tag = file.primary_tag_mut().ok_or("no tag")?;
                // (lofty cuts the old date after four bytes, be it inside a letter.)
                if tag.get_string(&ItemKey::RecordingDate).is_some_and(|d| !d.is_char_boundary(4)) && changes.iter().any(|c| c.0 == tagedit::YEAR) {
                    tag.remove_key(&ItemKey::RecordingDate);
                }
                apply(tag, &changes);
                file.save_to_path(copy, WriteOptions::default()).map_err(|e| said(&e))
            }
        }
    };
    in_a_copy(path, |copy| change(copy).and_then(|()| good(copy)))
}

/// The same for Ogg, where a song can have several artists: the first, which the
/// box shows, is changed, and the others stay (`set_artist` would drop them).
fn apply_first(tag: &mut lofty::ogg::VorbisComments, changes: &[Change]) {
    // (By hand: lofty's `remove` turns the order of what stays around, and with it who the first artist is.)
    let mut items: Vec<(String, String)> = tag.take_items().collect();
    let mut others = Vec::new();
    for (i, v) in changes {
        let key = match *i {
            tagedit::TITLE => "TITLE",
            tagedit::ARTIST => "ARTIST",
            tagedit::ALBUM => "ALBUM",
            tagedit::GENRE => "GENRE",
            tagedit::COMMENT => "COMMENT",
            _ => {
                others.push((*i, v.clone()));
                continue;
            }
        };
        let this = |k: &str| k.eq_ignore_ascii_case(key);
        if v.is_empty() {
            items.retain(|(k, _)| !this(k));
        } else if let Some(first) = items.iter_mut().find(|(k, _)| this(k)) {
            first.1 = v.clone();
        } else {
            items.push((key.into(), v.clone()));
        }
    }
    items.iter().for_each(|(k, v)| tag.push(k.clone(), v.clone()));
    apply(tag, &others);
    let mut now: Vec<(String, String)> = tag.take_items().collect();
    now.sort_by_key(|n| items.iter().position(|i| i == n).unwrap_or(usize::MAX));
    now.into_iter().for_each(|(k, v)| tag.push(k, v));
}

/// A song from Local Media is a file here, though it plays by a link.
fn as_file(mut e: Entry, find: impl Fn(&str) -> Option<PathBuf>) -> Entry {
    let id = e.url.as_deref().and_then(|u| u.strip_prefix("/media/local/")).map(|u| u.split('?').next().unwrap_or(u));
    if let Some(path) = id.and_then(find) {
        (e.path, e.url) = (path, None);
    }
    e
}

fn apply<T: lofty::prelude::Accessor>(tag: &mut T, changes: &[Change]) {
    for (i, v) in changes {
        let v = v.clone();
        match *i {
            tagedit::TITLE if v.is_empty() => tag.remove_title(),
            tagedit::TITLE => tag.set_title(v),
            tagedit::ARTIST if v.is_empty() => tag.remove_artist(),
            tagedit::ARTIST => tag.set_artist(v),
            tagedit::ALBUM if v.is_empty() => tag.remove_album(),
            tagedit::ALBUM => tag.set_album(v),
            tagedit::YEAR => match v.parse::<u32>() {
                Ok(y) => tag.set_year(y),
                Err(_) => tag.remove_year(),
            },
            tagedit::TRACK => {
                let (n, of) = tagedit::track(&v).map_or((None, None), |(n, of)| (Some(n), of));
                match n {
                    Some(n) => tag.set_track(n),
                    None => tag.remove_track(),
                }
                match of {
                    Some(n) => tag.set_track_total(n),
                    None => tag.remove_track_total(),
                }
            }
            tagedit::GENRE if v.is_empty() => tag.remove_genre(),
            tagedit::GENRE => tag.set_genre(v),
            _ if v.is_empty() => tag.remove_comment(),
            _ => tag.set_comment(v),
        }
    }
}

/// Changes a file in a copy beside it, which then takes its place: cut short
/// (a full disk, no power), the music is still whole. It may be playing, too.
fn in_a_copy(path: &std::path::Path, change: impl Fn(&std::path::Path) -> Result<(), String>) -> Result<(), String> {
    // (Behind a link, the file itself.)
    let path = &path.canonicalize().map_err(|e| e.to_string())?;
    let mut name = std::ffi::OsString::from(".gamp-");
    name.push(path.file_name().unwrap_or_default());
    let copy = path.with_file_name(name);
    let made = std::fs::metadata(path).and_then(|m| m.created());
    // (Copied first for what isn't in it: its permissions, its place in the Finder.)
    let done = std::fs::copy(path, &copy).map_err(|e| e.to_string()).and_then(|_| {
        change(&copy)?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&copy)
            .and_then(|f| {
                // (The day it was made stays; the day it was changed is today, or no
                // backup would notice.)
                #[cfg(target_os = "macos")]
                use std::os::macos::fs::FileTimesExt;
                #[cfg(windows)]
                use std::os::windows::fs::FileTimesExt;
                #[cfg(any(target_os = "macos", windows))]
                if let Ok(t) = made {
                    let _ = f.set_times(std::fs::FileTimes::new().set_created(t));
                }
                #[cfg(not(any(target_os = "macos", windows)))]
                let _ = &made;
                gamp_core::store::on_disk(&f)
            }).and_then(|()| std::fs::rename(&copy, path)).map_err(|e| e.to_string())
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&copy);
    }
    done
}

impl App {
    /// Shows the box for the first selected track, else the playing one.
    pub(crate) fn info_show_selected(&mut self) {
        let i = self.pl.selected.iter().next().copied().unwrap_or(self.playlist.current);
        self.info_show(Some(i));
    }

    pub(crate) fn info_show(&mut self, index: Option<usize>) {
        let Some(e) = index.and_then(|i| self.playlist.entries.get(i)).cloned() else {
            self.say("NOTHING TO SHOW");
            self.message_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
            return;
        };
        let e = as_file(e, gamp_core::library::path_of);
        let n = index.map(|i| i + 1).unwrap_or(0);
        let v = &mut self.info.view;
        v.fields.clear();
        v.status.clear();
        self.info.index = index;
        self.info.path = None;
        self.info.focus = None;
        self.info.shown += 1;
        self.info.file = e.url.is_none().then(|| e.path.clone());
        let (mut rows, duration, place) = match &e.url {
            None => {
                v.status = "Loading…".into();
                (vec![("Title".to_owned(), e.title.clone())], e.duration, e.path.display().to_string())
            }
            Some(u) => {
                let mut rows = vec![("Title".to_owned(), e.title.clone())];
                if !e.artist.is_empty() {
                    rows.push(("Artist".to_owned(), e.artist.clone()));
                }
                rows.push(("Source".to_owned(), gamp_ui::lang::t(if e.live { "Internet stream" } else { "Network track" }).to_owned()));
                // What's playing right now tells us its format.
                if index == Some(self.playlist.current) && self.main.state != gamp_ui::main_window::PlayState::Stopped {
                    let mut f = Vec::new();
                    if let Some(k) = self.main.kbps.filter(|k| *k > 0) {
                        f.push(format!("{k} kbps"));
                    }
                    if let Some(k) = self.main.khz {
                        f.push(format!("{k} kHz"));
                    }
                    if let Some(st) = self.main.stereo {
                        f.push(if st { "stereo".to_owned() } else { "mono".to_owned() });
                    }
                    if !f.is_empty() {
                        rows.push(("Format".to_owned(), f.join(", ")));
                    }
                }
                (rows, e.duration, self.backend.as_ref().map(|b| b.url(u)).unwrap_or_else(|| u.clone()))
            }
        };
        if let Some(d) = duration.filter(|_| !e.live) {
            rows.push(("Length".to_owned(), clock(d)));
        }
        let name = match &e.url {
            None => e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            Some(_) => e.display(),
        };
        let v = &mut self.info.view;
        v.heading = format!("{n}. {name}");
        v.rows = rows;
        v.place = place;
        v.focused = true;
        self.info.open = true;
        if e.url.is_none() {
            // (While it is being written: read when that is done, or the box would show the old tags.)
            if !self.info_pending(&e.path) {
                self.info_read(e);
            }
        }
        // Tall enough for everything, wrapped.
        self.resize_window(Kind::Info);
        if let Some(w) = self.wins.get_mut(&Kind::Info) {
            w.show(true);
            if let Some(window) = &w.window {
                window.focus_window();
            }
        }
        self.mark(Kind::Info);
    }

    /// Whether tags for this file are being written, or wait for that.
    fn info_pending(&self, path: &std::path::Path) -> bool {
        self.info.writing.as_deref() == Some(path) || self.info.next.iter().any(|n| n.0 == path)
    }

    fn info_read(&mut self, e: Entry) {
        let (song, shown) = (e.clone(), self.info.shown);
        self.soon(move || file_info(&song), move |app, got| {
            if app.info.shown == shown {
                app.info_fill(e.path, got);
            }
        });
    }

    /// The file's own tags have been read: they can be changed now.
    fn info_fill(&mut self, path: PathBuf, (tags, mut rows, duration): (Vec<String>, Vec<(String, String)>, Option<f64>)) {
        if let Some(d) = duration {
            rows.push(("Length".to_owned(), clock(d)));
        }
        let v = &mut self.info.view;
        v.status.clear();
        v.rows = rows;
        v.fields = TAGS.iter().zip(tags).map(|(l, t)| (l.to_string(), Field { value: t, ..Default::default() })).collect();
        self.info.path = Some(path);
        self.info_focus(Some(0));
        self.resize_window(Kind::Info);
        self.mark(Kind::Info);
    }

    pub(crate) fn info_hide(&mut self) {
        self.info.open = false;
        if let Some(w) = self.wins.get_mut(&Kind::Info) {
            w.show(false);
        }
    }

    fn info_focus(&mut self, i: Option<usize>) {
        self.info.focus = i;
        for (n, (_, f)) in self.info.view.fields.iter_mut().enumerate() {
            f.focused = Some(n) == i;
            if f.focused {
                f.end();
            }
        }
        self.mark(Kind::Info);
    }

    /// Writes the fields to the file and shows the new tags in the list.
    pub(crate) fn info_save(&mut self) {
        let Some(path) = self.info.path.clone() else { return };
        let tags: Vec<String> = self.info.view.fields.iter().map(|(_, f)| f.value.clone()).collect();
        let shown = self.info.shown;
        self.info.view.status = "Saving…".into();
        self.mark(Kind::Info);
        if self.info.saving > 0 {
            // One at a time; what was typed since follows.
            self.info.next.retain(|n| n.0 != path);
            self.info.next.push((path, tags, shown));
            return;
        }
        self.info_write(path, tags, shown);
    }

    fn info_write(&mut self, path: PathBuf, tags: Vec<String>, shown: u64) {
        self.info.saving = 1;
        self.info.writing = Some(path.clone());
        let (file, typed) = (path.clone(), tags.clone());
        // (A long recording is copied and compared: seconds.)
        use lofty::file::TaggedFileExt;
        let save = move || save_tags(&file, &tags).map(|()| (Entry::read(&file), gamp_core::library::read_tags(&file).ok().and_then(|f| f.primary_tag().map(self::shown))));
        // (A song so damaged that reading it ends the thread is an error like any other.)
        let work = move || std::panic::catch_unwind(std::panic::AssertUnwindSafe(save)).unwrap_or_else(|_| Err("the file is damaged".into()));
        self.soon(work, move |app, saved| {
            (app.info.saving, app.info.writing) = (0, None);
            let status = match saved {
                Ok((fresh, now)) => {
                    // (By the file: the list may have been sorted since. A part has its own name.)
                    let link = format!("/media/local/{}", gamp_core::library::id_for(&path));
                    let this = |e: &Entry| e.url.as_deref().map_or(e.path == path, |u| u.split('?').next() == Some(&link));
                    for e in app.playlist.entries.iter_mut().filter(|e| this(e) && e.start == 0.0 && e.end.is_none()) {
                        (e.title, e.artist) = (fresh.title.clone(), fresh.artist.clone());
                    }
                    app.update_title();
                    app.mark(Kind::Playlist);
                    // What the file holds now, where nothing else was typed since.
                    if let Some(now) = now.filter(|_| app.info.shown == shown) {
                        for (((_, f), typed), now) in app.info.view.fields.iter_mut().zip(typed).zip(now) {
                            if f.value == typed && f.value != now {
                                f.value = now;
                                f.end();
                            }
                        }
                    }
                    "Saved".into()
                }
                Err(e) => gamp_ui::lang::tf("Can't save: {}", &[&e]),
            };
            if app.info_pending(&path) {
                // (Its next tags are waiting: said when they are in.)
            } else if app.info.shown == shown {
                app.info.view.status = status;
            } else {
                if status != "Saved" {
                    app.say(&status);
                }
                // Opened again meanwhile: now it can be read.
                if app.info.open && app.info.path.is_none() && app.info.file.as_ref() == Some(&path) {
                    let song = app.playlist.entries.iter().find(|e| e.url.is_none() && e.path == path).cloned();
                    app.info_read(song.unwrap_or(Entry { path, ..Default::default() }));
                }
            }
            app.mark(Kind::Info);
            if !app.info.next.is_empty() {
                let (path, tags, shown) = app.info.next.remove(0);
                app.info_write(path, tags, shown);
            }
        });
    }

    /// Closing Gamp right after Save: the file gets its tags first.
    pub(crate) fn finish_saving(&mut self) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while self.info.saving > 0 && std::time::Instant::now() < end {
            self.jobs_tick();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Everything in the box, to the clipboard.
    pub(crate) fn info_copy(&mut self) {
        crate::clipboard::set(&self.info.view.text());
        self.info.view.status = "Copied".into();
        self.mark(Kind::Info);
    }

    pub(crate) fn info_key(&mut self, key: &Key, text: Option<&str>) {
        let cmd = self.modifiers.control_key() || self.modifiers.super_key();
        if cmd && matches!(key, Key::Character(c) if c.as_str() == "c") {
            return self.info_copy();
        }
        let n = self.info.view.fields.len();
        match key {
            Key::Named(NamedKey::Escape) => return self.info_hide(),
            Key::Named(NamedKey::Enter) => {
                if self.info.path.is_some() {
                    self.info_save();
                } else {
                    self.info_hide();
                }
                return;
            }
            Key::Named(NamedKey::Tab) if n > 0 => {
                let back = self.modifiers.shift_key();
                let next = match self.info.focus {
                    Some(i) if back => (i + n - 1) % n,
                    Some(i) => (i + 1) % n,
                    None => 0,
                };
                return self.info_focus(Some(next));
            }
            Key::Named(NamedKey::ArrowDown) if n > 0 => return self.info_focus(Some(self.info.focus.map(|i| (i + 1) % n).unwrap_or(0))),
            Key::Named(NamedKey::ArrowUp) if n > 0 => return self.info_focus(Some(self.info.focus.map(|i| (i + n - 1) % n).unwrap_or(0))),
            _ => {}
        }
        let Some(f) = self.info.focus.and_then(|i| self.info.view.fields.get_mut(i)).map(|(_, f)| f) else { return };
        match key {
            Key::Named(NamedKey::Backspace) => f.backspace(),
            Key::Named(NamedKey::Delete) => f.delete(),
            Key::Named(NamedKey::ArrowLeft) => f.move_caret(-1),
            Key::Named(NamedKey::ArrowRight) => f.move_caret(1),
            Key::Named(NamedKey::Home) => f.caret = 0,
            Key::Named(NamedKey::End) => f.end(),
            Key::Character(c) if cmd && c.as_str() == "v" => {
                if let Some(t) = crate::clipboard::get() {
                    f.insert(t.lines().next().unwrap_or(""));
                }
            }
            Key::Character(c) if cmd && c.as_str() == "a" => f.end(),
            _ => {
                if let Some(t) = text.filter(|t| !cmd && !t.chars().any(char::is_control)) {
                    f.insert(t);
                }
            }
        }
        self.info.view.status.clear();
        self.mark(Kind::Info);
    }

    fn info_hot(&self, x: i32, y: i32) -> Option<Hot> {
        self.info.hots.iter().rev().find(|(_, r)| lw::inside(*r, x, y)).map(|(h, _)| h.clone())
    }

    pub(crate) fn info_press(&mut self, x: i32, y: i32) {
        match self.info_hot(x, y) {
            Some(h @ (Hot::Close | Hot::Button(_))) => self.info.view.pressed = Some(h),
            Some(Hot::Form(label)) => {
                let i = self.info.view.fields.iter().position(|(l, _)| *l == label);
                self.info_focus(i);
            }
            None if y < 20 => self.start_drag(Kind::Info),
            _ => {}
        }
        self.mark(Kind::Info);
    }

    pub(crate) fn info_release(&mut self) {
        let Some(pressed) = self.info.view.pressed.take() else { return };
        self.mark(Kind::Info);
        let (x, y) = self.win(Kind::Info).map(|w| w.cursor).unwrap_or((0, 0));
        if self.info_hot(x, y) != Some(pressed.clone()) {
            return;
        }
        match pressed {
            Hot::Button(id) if id == "save" => self.info_save(),
            Hot::Button(id) if id == "copy" => self.info_copy(),
            _ => self.info_hide(),
        }
    }

    pub(crate) fn info_redraw(&mut self) {
        if let Some(w) = self.wins.get_mut(&Kind::Info) {
            self.info.hots = iw::draw(&mut w.frame, &self.skin, &self.info.view);
            w.present();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_of_the_library_is_a_file() {
        let e = |u: &str| as_file(Entry { url: Some(u.into()), ..Default::default() }, |id| (id == "42").then(|| "/m/a.mp3".into()));
        assert_eq!((e("/media/local/42?s=1").url, e("/media/local/42").path), (None, PathBuf::from("/m/a.mp3")));
        assert!(e("/media/local/43").url.is_some() && e("/media/remote/radio/42").url.is_some());
    }

    /// Saving one field leaves the rest of the file's tag as it was.
    #[test]
    fn saving_a_title_keeps_what_the_box_does_not_show() {
        let frame = |id: &[u8; 4], body: &[u8]| [&id[..], &(body.len() as u32).to_be_bytes(), &[0, 0], body].concat();
        let chapter = [&b"c1\0"[..], &0u32.to_be_bytes(), &5000u32.to_be_bytes(), &[0xff; 8], &frame(b"TIT2", b"\x03One")].concat();
        let frames = [
            frame(b"TIT2", b"\x03Old"),
            frame(b"TDRC", b"\x032001-05-03"),
            frame(b"CHAP", &chapter),
            frame(b"PRIV", b"me\0data"),
            frame(b"TXXX", b"\x03MOOD\0calm"),
        ]
        .concat();
        let mut file = [&b"ID3\x04\0\0\0\0"[..], &[(frames.len() >> 7) as u8, (frames.len() & 127) as u8], &frames].concat();
        let mut audio = vec![0u8; 417];
        audio[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
        file.extend(audio.repeat(50));
        let path = std::env::temp_dir().join(format!("gamp-tags-{}.mp3", std::process::id()));
        std::fs::write(&path, &file).unwrap();
        let (mut tags, _, _) = file_info(&Entry { path: path.clone(), ..Default::default() });
        tags[0] = "New".into();
        save_tags(&path, &tags).unwrap();
        let after = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let has = |b: &[u8]| after.windows(b.len()).any(|w| w == b);
        let lost: Vec<&str> = [("New", &b"New"[..]), ("full date", b"2001-05-03"), ("chapters", b"CHAP"), ("private frame", b"PRIV"), ("own field", b"MOOD")].iter().filter(|(_, b)| !has(b)).map(|(n, _)| *n).collect();
        assert!(lost.is_empty(), "lost: {lost:?}");
        assert!(has(&audio.repeat(50)), "the music itself");
    }

    fn saved(name: &str, file: &[u8], change: impl Fn(&mut Vec<String>)) -> Vec<u8> {
        let path = std::env::temp_dir().join(format!("gamp-kept-{}-{name}", std::process::id()));
        std::fs::write(&path, file).unwrap();
        let (mut tags, _, _) = file_info(&Entry { path: path.clone(), ..Default::default() });
        change(&mut tags);
        save_tags(&path, &tags).unwrap();
        let after = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        after
    }

    /// Every frame of an ID3v2 tag, whole, in no order.
    fn id3(file: &[u8]) -> Vec<Vec<u8>> {
        let size = |b: &[u8], bits: u32| b.iter().fold(0usize, |n, b| n << bits | usize::from(*b));
        let (end, mut at, mut frames) = (10 + size(&file[6..10], 7), 10, Vec::new());
        while at + 10 <= end && file[at] != 0 {
            let n = 10 + size(&file[at + 4..at + 8], if file[3] == 4 { 7 } else { 8 });
            frames.push([&file[at..at + 4], &file[at + 10..at + n]].concat());
            at += n;
        }
        frames.sort();
        frames
    }

    #[test]
    fn every_other_mp3_frame_survives_byte_for_byte() {
        let utf16 = |t: &str| [&[1u8, 0xff, 0xfe][..], &t.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()].concat();
        for version in [3u8, 4] {
            let frame = |id: &[u8; 4], body: &[u8]| {
                let n = body.len();
                let size = if version == 4 { [0, 0, (n >> 7) as u8, (n & 127) as u8] } else { (n as u32).to_be_bytes() };
                [&id[..], &size, &[0, 0], body].concat()
            };
            let mut list = vec![
                frame(b"TIT2", b"\x00Old"),
                frame(b"TPE1", if version == 4 { b"\x03First\0Second" } else { b"\x00First/Second" }),
                frame(b"TCON", if version == 4 { b"\x03Rock\0Pop" } else { b"\x00(17)(13)" }),
                frame(b"TRCK", b"\x0003"),
                frame(b"TPE2", b"\x00Band"),
                frame(b"TALB", &utf16("\u{30a2}lbum")),
                frame(b"TBPM", b"\x00128"),
                frame(b"TKEY", b"\x00Am"),
                frame(b"TSRC", b"\x00USABC1234567"),
                frame(b"TXXX", b"\x00MOOD\0calm"),
                frame(b"TXXX", b"\x00replaygain_track_gain\0-6.02 dB"),
                frame(b"COMM", b"\x00eng\0A comment"),
                frame(b"COMM", b"\x00engiTunNORM\0 00000A"),
                frame(b"USLT", b"\x00eng\0Words of it"),
                frame(b"POPM", b"me@x\0\xc4\0\0\0\x07"),
                frame(b"PCNT", b"\0\0\0\x09"),
                frame(b"UFID", b"http://musicbrainz.org\0abc"),
                frame(b"WOAR", b"http://example.com/a"),
                frame(b"WXXX", b"\x00shop\0http://example.com/b"),
                frame(b"PRIV", b"me\0\x01\x02\xff"),
                frame(b"GEOB", b"\x00a/b\0f\0d\0\x01\x02"),
                frame(b"APIC", b"\x00image/png\0\x03cover\0\x89PNGdata"),
                frame(b"APIC", b"\x00image/png\0\x04back\0\x89PNGmore"),
                frame(b"SYLT", b"\x00eng\x02\x01\0Words\0\0\0\0\x01"),
                frame(b"CHAP", &[&b"c1\0"[..], &[0; 8], &[0xff; 8], &frame(b"TIT2", b"\x00One")].concat()),
                frame(b"CTOC", b"toc\0\x03\x01c1\0"),
                frame(b"XYZQ", b"\x01\x02unknown"),
            ];
            list.push(if version == 4 { frame(b"TDRC", b"\x032001-05-03") } else { frame(b"TYER", b"\x002001") });
            list.push(if version == 4 { frame(b"TIPL", b"\x03producer\0Him") } else { frame(b"TDAT", b"\x000305") });
            let frames = list.concat();
            let mut file = [&b"ID3"[..], &[version, 0, 0, 0, 0, (frames.len() >> 7) as u8, (frames.len() & 127) as u8], &frames].concat();
            let mut audio = vec![0u8; 417];
            audio[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
            file.extend(audio.repeat(50));
            let after = saved(&format!("v{version}.mp3"), &file, |t| t[0] = "New".into());
            let but_title = |f: &[u8]| id3(f).into_iter().filter(|f| !f.starts_with(b"TIT2")).collect::<Vec<_>>();
            let (a, b) = (but_title(&file), but_title(&after));
            let show = |v: &[Vec<u8>], w: &[Vec<u8>]| v.iter().filter(|f| !w.contains(f)).map(|f| String::from_utf8_lossy(f).into_owned()).collect::<Vec<_>>();
            assert_eq!(after[3], version, "the tag's version");
            assert!(a == b, "2.{version}: lost {:#?}\ninstead {:#?}", show(&a, &b), show(&b, &a));
            assert!(after.ends_with(&audio.repeat(50)), "the music");
        }
    }

    /// A save that breaks off leaves the file as it was, and nothing beside it.
    #[test]
    fn a_save_cut_short_leaves_the_song_alone() {
        let dir = std::env::temp_dir().join(format!("gamp-cut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("a.mp3");
        std::fs::write(&song, b"music").unwrap();
        let half = |p: &std::path::Path| {
            std::fs::write(p, b"mu").unwrap();
            Err("the disk is full".to_owned())
        };
        assert!(in_a_copy(&song, half).is_err());
        assert_eq!(std::fs::read(&song).unwrap(), b"music");
        in_a_copy(&song, |p| std::fs::write(p, b"new").map_err(|e| e.to_string())).unwrap();
        assert_eq!(std::fs::read(&song).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The bytes behind each comment of a FLAC, in their order, and its other blocks.
    fn flac(file: &[u8]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let (mut at, mut comments, mut blocks) = (4, Vec::new(), Vec::new());
        loop {
            let (kind, n) = (file[at] & 0x7f, u32::from_be_bytes([0, file[at + 1], file[at + 2], file[at + 3]]) as usize);
            let (last, body) = (file[at] & 0x80 != 0, &file[at + 4..at + 4 + n]);
            at += 4 + n;
            match kind {
                4 => {
                    let word = |i: usize| u32::from_le_bytes(body[i..i + 4].try_into().unwrap()) as usize;
                    let mut i = 4 + word(0) + 4;
                    while i < n {
                        comments.push(body[i + 4..i + 4 + word(i)].to_vec());
                        i += 4 + word(i);
                    }
                }
                1 => {}
                _ => blocks.push([&[kind][..], body].concat()),
            }
            if last {
                break;
            }
        }
        comments.sort();
        blocks.push(file[at..].to_vec());
        (comments, blocks)
    }

    #[test]
    fn every_other_flac_comment_survives_byte_for_byte() {
        let list = [
            "TITLE=Old", "ARTIST=First", "ARTIST=Second", "GENRE=Rock", "GENRE=Pop", "TRACKNUMBER=03", "TRACKTOTAL=09", "DATE=2001-05-03", "ALBUM ARTIST=Band", "ALBUMARTIST=Band",
            "COMMENT=One", "COMMENT=Two", "DESCRIPTION=x", "MyOwnField=kept", "REPLAYGAIN_TRACK_GAIN=-6.02 dB", "MUSICBRAINZ_TRACKID=abc", "LYRICS=la\nla", "ISRC=US1", "PERFORMER=A", "PERFORMER=B", "DISCNUMBER=1/2",
        ];
        // (Real sound: it is compared too. Without ffmpeg this test passes over itself.)
        let real = std::env::temp_dir().join(format!("gamp-real-{}.flac", std::process::id()));
        if !ff(&[], &real) {
            return;
        }
        let real = (std::fs::read(&real).unwrap(), std::fs::remove_file(&real)).0;
        let sound = flac(&real).1.pop().unwrap();
        let make = |list: &[&str]| {
            let mut body = [&4u32.to_le_bytes()[..], b"test", &(list.len() as u32).to_le_bytes()].concat();
            list.iter().for_each(|c| body.extend([&(c.len() as u32).to_le_bytes()[..], c.as_bytes()].concat()));
            let block = |kind: u8, body: &[u8]| [&[kind][..], &(body.len() as u32).to_be_bytes()[1..], body].concat();
            let info = &real[8..42];
            let text = |t: &str| [&(t.len() as u32).to_be_bytes()[..], t.as_bytes()].concat();
            let picture = [&3u32.to_be_bytes()[..], &text("image/png"), &text("cover"), &[0; 16], &text("PNGdata")].concat();
            [&b"fLaC"[..], &block(0, info), &block(2, b"appldata"), &block(3, &[7; 18]), &block(6, &picture), &block(0x84, &body), &sound].concat()
        };
        let file = make(&list);
        let after = flac(&saved("k.flac", &file, |t| t[0] = "New".into()));
        let mut want = flac(&file);
        want.0.retain(|c| c != b"TITLE=Old");
        want.0.push(b"TITLE=New".to_vec());
        want.0.sort();
        let show = |v: &[Vec<u8>]| v.iter().map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>();
        assert_eq!(show(&after.0), show(&want.0));
        assert!(after.1 == want.1, "the other blocks and the music");
        // A year typed over one in other letters.
        let old = make(&["TITLE=Song", "DATE=平成元年"]);
        assert!(show(&flac(&saved("y.flac", &old, |t| t[3] = "1989".into())).0).iter().any(|c| c.ends_with("=1989")));
    }

    /// Every entry of an M4A's tag, whole (without ffmpeg this test passes over itself).
    #[test]
    fn every_other_m4a_entry_survives_byte_for_byte() {
        let path = std::env::temp_dir().join(format!("gamp-ff-{}.m4a", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=duration=1", "-metadata", "title=Old", "-metadata", "artist=A", "-c:a", "aac"])
            .arg(&path)
            .status();
        if !made.is_ok_and(|s| s.success()) {
            return;
        }
        let atom = |kind: &[u8; 4], body: &[u8]| [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat();
        let data = |kind: u32, body: &[u8]| atom(b"data", &[&kind.to_be_bytes()[..], &[0; 4], body].concat());
        let own = |name: &str, v: &str| atom(b"----", &[atom(b"mean", b"\0\0\0\0com.apple.iTunes"), atom(b"name", &[&[0; 4], name.as_bytes()].concat()), data(1, v.as_bytes())].concat());
        let list = [
            atom(b"\xa9nam", &data(1, b"Old")),
            atom(b"\xa9ART", &[data(1, b"First"), data(1, b"Second")].concat()),
            atom(b"aART", &data(1, b"Band")),
            atom(b"\xa9gen", &[data(1, b"Rock"), data(1, b"Pop")].concat()),
            atom(b"\xa9day", &data(1, b"2001-05-03T07:00:00Z")),
            atom(b"trkn", &data(0, &[0, 0, 0, 3, 0, 9, 0, 0])),
            atom(b"disk", &data(0, &[0, 0, 0, 1, 0, 2])),
            atom(b"cpil", &data(21, &[1])),
            atom(b"tmpo", &data(21, &[0, 128])),
            atom(b"covr", &[data(14, b"\x89PNGone"), data(13, b"\xff\xd8\xfftwo")].concat()),
            atom(b"\xa9lyr", &data(1, b"la\nla")),
            atom(b"soar", &data(1, b"First, The")),
            own("iTunNORM", " 00000A"),
            own("replaygain_track_gain", "-6.02 dB"),
            own("MOOD", "calm"),
        ];
        // In place of ffmpeg's own list (the last thing in the file).
        let mut file = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let at = |f: &[u8], k: &[u8]| f.windows(4).rposition(|w| w == k).unwrap() - 4;
        let size = |f: &[u8], i: usize| u32::from_be_bytes(f[i..i + 4].try_into().unwrap());
        let (ilst, new) = (at(&file, b"ilst"), atom(b"ilst", &list.concat()));
        let grown = new.len() as i64 - i64::from(size(&file, ilst));
        for k in [b"moov", b"udta", b"meta"] {
            let i = at(&file, k);
            let n = (i64::from(size(&file, i)) + grown) as u32;
            file[i..i + 4].copy_from_slice(&n.to_be_bytes());
        }
        file.splice(ilst..ilst + size(&file, ilst) as usize, new);
        let entries = |f: &[u8]| {
            let i = at(f, b"ilst");
            let (mut p, end, mut v) = (i + 8, i + size(f, i) as usize, Vec::new());
            while p < end {
                let n = size(f, p) as usize;
                if &f[p + 4..p + 8] != b"\xa9nam" {
                    v.push(String::from_utf8_lossy(&f[p..p + n]).into_owned());
                }
                p += n;
            }
            v.sort();
            v
        };
        let after = saved("k.m4a", &file, |t| t[0] = "New".into());
        assert_eq!(entries(&after), entries(&file));
        assert!(after.windows(3).any(|w| w == b"New"));
    }

    /// Every field, changed and emptied, in each kind of file: read back by the
    /// library, and the music decoded from it is the same (without ffmpeg this passes over itself).
    #[test]
    fn every_field_can_be_changed_in_every_kind_of_file() {
        let dir = std::env::temp_dir().join(format!("gamp-kinds-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ff = |args: &[&str], out: &std::path::Path| std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y"]).args(args).arg(out).status().is_ok_and(|s| s.success());
        let sound = |f: &std::path::Path| std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-i"]).arg(f).args(["-map", "0:a", "-c", "copy", "-f", "md5", "-"]).output().unwrap().stdout;
        for (name, more) in [
            ("a.mp3", vec!["-id3v2_version", "3"]), ("b.mp3", vec!["-id3v2_version", "4"]), ("bare.mp3", vec!["-id3v2_version", "0", "-map_metadata", "-1"]), ("a.flac", vec![]),
            ("a.m4a", vec!["-c:a", "aac"]), ("front.m4a", vec!["-c:a", "aac", "-movflags", "+faststart"]), ("bare.m4a", vec!["-c:a", "aac", "-map_metadata", "-1"]),
            ("a.opus", vec!["-c:a", "libopus"]), ("a.ogg", vec!["-c:a", "vorbis", "-strict", "-2", "-ac", "2"]), ("a.wav", vec![]), ("a.aiff", vec!["-write_id3v2", "1"]),
        ] {
            let p = dir.join(name);
            let mut args = vec!["-f", "lavfi", "-i", "sine=duration=2:sample_rate=48000", "-metadata", "title=Old", "-metadata", "artist=A", "-metadata", "comment=c", "-metadata", "date=1999-02-03"];
            args.extend(more);
            if !ff(&args, &p) {
                eprintln!("no ffmpeg for {name}");
                continue;
            }
            let before = sound(&p);
            let info = || file_info(&Entry { path: p.clone(), ..Default::default() }).0;
            let long = "Größe – 音楽 ".repeat(300).trim().to_owned();
            for want in [["New", "Ä–音", &long, "2001", "3/9", "Rock", "said"], ["N", "B", "C", "1987", "4", "Pop", "more"], ["Last", "", "", "", "", "", ""]] {
                let want: Vec<String> = want.iter().map(|s| s.to_string()).collect();
                save_tags(&p, &want).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(info(), want, "{name}");
                assert_eq!(sound(&p), before, "{name}: the music");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn ff(args: &[&str], out: &std::path::Path) -> bool {
        std::process::Command::new("ffmpeg").args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=duration=2:sample_rate=48000"]).args(args).arg(out).status().is_ok_and(|s| s.success())
    }

    /// Two or more tags in one file, no room left, a cover of 10 MB, a file that is cut off,
    /// one that can't be written: saved right, or left alone, never half (needs ffmpeg).
    #[test]
    fn odd_and_broken_files_are_saved_right_or_left_alone() {
        let dir = std::env::temp_dir().join(format!("gamp-odd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mp3, m4a, flac) = (dir.join("a.mp3"), dir.join("a.m4a"), dir.join("a.flac"));
        if !(ff(&["-id3v2_version", "3", "-metadata", "title=Old"], &mp3) && ff(&["-c:a", "aac", "-movflags", "+faststart", "-metadata", "title=Old"], &m4a) && ff(&["-metadata", "title=Old"], &flac)) {
            return;
        }
        let read = |p: &std::path::Path| std::fs::read(p).unwrap();
        let sizes = |n: usize| [(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127];
        let frame = |id: &[u8; 4], body: &[u8]| [&id[..], &(body.len() as u32).to_be_bytes(), &[0, 0], body].concat();
        let tag = |frames: &[u8]| [&b"ID3\x03\0\0"[..], &sizes(frames.len()), frames].concat();
        let music = { let m = read(&mp3); let n = 10 + m[6..10].iter().fold(0, |n, b| n << 7 | usize::from(*b)); m[n..].to_vec() };
        let big = frame(b"APIC", &[&b"\0image/jpeg\0\x03\0"[..], &vec![0x5a; 10 << 20]].concat());
        let v1 = [&b"TAG"[..], &[b'x'; 125]].concat();
        let ape = [&b"APETAGEX"[..], &2000u32.to_le_bytes(), &44u32.to_le_bytes(), &1u32.to_le_bytes(), &[0; 12], &4u32.to_le_bytes(), &0u32.to_le_bytes(), b"Mood\0calm", b"APETAGEX", &2000u32.to_le_bytes(), &49u32.to_le_bytes(), &1u32.to_le_bytes(), &[0; 12]].concat();
        let old = frame(b"TIT2", b"\0Old");
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("cover.mp3", [tag(&[&old[..], &big].concat()), music.clone()].concat()),
            ("threetags.mp3", [tag(&old), music.clone(), ape, v1.clone()].concat()),
            ("twotags.mp3", [tag(&old), tag(&frame(b"TIT2", b"\0Second")), music.clone()].concat()),
            ("onlyv1.mp3", [music.clone(), v1].concat()),
            ("unsync.mp3", [&b"ID3\x03\0\x80"[..], &sizes(old.len()), &old, &music].concat()),
            ("badsize.mp3", [&b"ID3\x03\0\0"[..], &sizes(old.len() + 5), &old, &[1, 2, 3, 4, 5], &music].concat()),
            ("cut.mp3", tag(&[&old[..], &big].concat())[..5000].to_vec()),
            ("id3.flac", [tag(&old), read(&flac)].concat()),
            ("cut.flac", read(&flac)[..60].to_vec()),
            ("cut.m4a", read(&m4a)[..900].to_vec()),
            ("junk.m4a", { let mut f = read(&m4a); let i = f.windows(4).position(|w| w == b"stco").unwrap(); f[i + 8] = 0xff; f }),
            ("full.m4a", read(&m4a)),
            ("full.flac", read(&flac)),
            ("empty.mp3", Vec::new()),
            ("wrongsize.wav", [&b"RIFF\xff\xff\xff\xffWAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x64\0\0\0"[..], &[1; 100]].concat()),
        ];
        let long = "Ünï – 音".repeat(2_000);
        let mut saved = Vec::new();
        for (name, bytes) in files {
            let p = dir.join(name);
            std::fs::write(&p, &bytes).unwrap();
            for title in ["New", &long, ""] {
                let before = read(&p);
                let mut tags = file_info(&Entry { path: p.clone(), ..Default::default() }).0;
                tags[0] = title.into();
                match save_tags(&p, &tags) {
                    Ok(()) => {
                        if read(&p) != before {
                            assert_eq!(file_info(&Entry { path: p.clone(), ..Default::default() }).0[0], title, "{name}");
                            saved.push(name);
                        }
                    }
                    Err(e) => assert!(read(&p) == before, "{name}: {e}, and changed all the same"),
                }
            }
        }
        for name in ["cover.mp3", "threetags.mp3", "full.m4a", "full.flac"] {
            assert_eq!(saved.iter().filter(|s| **s == name).count(), 3, "{name}: {saved:?}");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".gamp-")).count(), 0, "nothing is left beside them");
        // A read-only file stays, and says so.
        let mut only = std::fs::metadata(&mp3).unwrap().permissions();
        only.set_readonly(true);
        std::fs::set_permissions(&mp3, only.clone()).unwrap();
        let before = read(&mp3);
        assert!(save_tags(&mp3, &["X".into(), String::new(), String::new(), String::new(), String::new(), String::new(), String::new()]).is_err());
        assert!(read(&mp3) == before);
        #[allow(clippy::permissions_set_readonly_false)]
        only.set_readonly(false);
        let _ = std::fs::set_permissions(&mp3, only);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A drive that is full, and one that goes away in the middle: a disk image of 3 MB.
    /// `cargo test -p gamp a_full_drive -- --ignored`
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn a_full_drive_and_one_that_goes_away_leave_the_song() {
        let dir = std::env::temp_dir().join(format!("gamp-drive-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (img, at) = (dir.join("d.dmg"), dir.join("mnt"));
        let hdi = |a: &[&std::ffi::OsStr]| assert!(std::process::Command::new("hdiutil").args(a).arg("-quiet").status().unwrap().success(), "{a:?}");
        let o = std::ffi::OsStr::new;
        hdi(&[o("create"), o("-size"), o("3m"), o("-fs"), o("HFS+"), o("-volname"), o("GampTest"), img.as_os_str()]);
        let attach = || hdi(&[o("attach"), o("-nobrowse"), o("-mountpoint"), at.as_os_str(), img.as_os_str()]);
        attach();
        let p = at.join("a.mp3");
        assert!(ff(&["-id3v2_version", "3", "-metadata", "title=Old", "-b:a", "320k", "-ac", "2"], &p));
        let song = std::fs::read(&p).unwrap();
        // Filled up to less than the song needs.
        let mut n = 0;
        while std::fs::write(at.join(format!("fill{n}")), vec![1u8; 20_000]).is_ok() { n += 1 }
        let new = ["New", "", "", "", "", "", ""].map(String::from);
        let e = save_tags(&p, &new).unwrap_err();
        println!("full: {e}");
        assert!(std::fs::read(&p).unwrap() == song && !at.join(".gamp-a.mp3").exists());
        for i in 0..=n { let _ = std::fs::remove_file(at.join(format!("fill{i}"))); }
        // Pulled out while the copy is written.
        let e = in_a_copy(&p, |copy| {
            std::fs::write(copy, b"half").unwrap();
            hdi(&[o("detach"), o("-force"), at.as_os_str()]);
            Ok(())
        }).unwrap_err();
        println!("gone: {e}");
        attach();
        assert!(std::fs::read(&p).unwrap() == song);
        save_tags(&p, &new).unwrap();
        assert_eq!(file_info(&Entry { path: p.clone(), ..Default::default() }).0[0], "New");
        hdi(&[o("detach"), o("-force"), at.as_os_str()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
