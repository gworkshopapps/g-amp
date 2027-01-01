//! Coming back as you left it: windows (where, which are open, sizes),
//! double size, always on top, equalizer, volume, balance, shuffle,
//! repeat, the playlist and its current song, the skin, G-Drop's preset.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::app::{App, Kind};
use crate::playlist::Entry;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Session {
    // (In order: the same windows have to look the same, see `save_changes`.)
    pub windows: BTreeMap<String, (i32, i32, bool)>,
    /// `windows` are in desktop units (on a Mac, points; older sessions
    /// saved a Mac's physical pixels).
    pub units: bool,
    /// Older sessions: double size (now `size`).
    pub double: bool,
    pub size: f64,
    pub on_top: bool,
    pub donate_hidden: bool,
    /// Gamp 0.3.30's per-install stats id, erased on the next start.
    pub stats_id: String,
    /// Told about usage and problem reports.
    pub stats_told: bool,
    /// Usage and problem reports turned off.
    pub stats_off: bool,
    /// Answered with the right words: up to 0.3.59 the buttons said OK and Cancel on Windows.
    pub stats_words: bool,
    pub volume: f32,
    pub balance: f32,
    pub shuffle: bool,
    pub repeat: bool,
    pub eq_on: bool,
    pub eq_auto: bool,
    pub preamp: f32,
    pub bands: [f32; 10],
    pub tracks: Vec<SavedEntry>,
    pub current: usize,
    #[serde(with = "gamp_core::store::paths::opt")]
    pub skin: Option<PathBuf>,
    /// GAMP Modern, not GAMP Classic. (Missing until 0.3.51: those had Classic, and keep it.)
    pub modern: bool,
    pub playlist_size: (u32, u32),
    pub library_size: (u32, u32),
    pub vis_size: (u32, u32),
    pub vis_preset: usize,
    pub vis_mode: u8,
    /// G-Drop stays on its preset instead of changing by itself.
    pub vis_hold: bool,
    pub time_remaining: bool,
    pub shade: (bool, bool, bool),
    /// Where the current track was (seconds; 0 at its start or stopped).
    pub position: f64,
    /// The library's recent searches, by source.
    pub searches: BTreeMap<String, Vec<String>>,
    /// The language picked in Options › Language (none: the system's).
    pub lang: Option<String>,
    /// Spoken word's speed (0: never set, 1).
    pub speed: f32,
    pub crossfade: f32,
    pub crossfade_skips: bool,
    /// ReplayGain: 0 off, 1 track, 2 album; set once (older sessions: track).
    pub rg_mode: Option<u8>,
    pub rg_level: f32,
    /// Keyboard shortcuts changed in Settings (command id → key, "" = none).
    pub keys: std::collections::BTreeMap<String, String>,
    /// AI assistants may control Gamp.
    pub mcp: bool,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
pub struct SavedEntry {
    #[serde(with = "gamp_core::store::paths::opt")]
    pub path: Option<PathBuf>,
    pub url: Option<String>,
    pub live: bool,
    pub artist: String,
    pub title: String,
    pub duration: Option<f64>,
    pub start: f64,
    pub end: Option<f64>,
    pub spoken: bool,
}

fn name(k: Kind) -> &'static str {
    match k {
        Kind::Main => "main",
        Kind::Eq => "equalizer",
        Kind::Playlist => "playlist",
        Kind::Library => "library",
        Kind::Vis => "gdrop",
        Kind::Jump => "jump",
        Kind::Info => "info",
        Kind::Menu(_) => "menu",
    }
}

const FILE: &str = "session.json";

/// The place in the song, written every few seconds; the list, which can be
/// megabytes, only when it changed.
const PLACE: &str = "place.json";

#[derive(Serialize, Deserialize)]
struct Place {
    row: usize,
    key: String,
    position: f64,
}

/// A window size no larger than any screen, whatever a damaged file says.
fn sane((w, h): (u32, u32)) -> (u32, u32) {
    (w.min(8192), h.min(8192))
}

impl App {
    /// Something was clicked, typed or asked: saved a second later, together
    /// with whatever follows within that second.
    pub fn changed(&mut self) {
        self.save_due.get_or_insert_with(|| Instant::now() + Duration::from_secs(1));
    }

    /// Saves soon after a change, and every ten seconds for the place in the
    /// song: a force quit or a crash loses only a moment.
    pub fn save_tick(&mut self) {
        let due = self.save_due.is_some_and(|t| Instant::now() >= t);
        if due || self.last_save.elapsed() > Duration::from_secs(10) {
            // (A change waiting to be saved goes along now.)
            let due = self.save_due.take().is_some();
            self.last_save = Instant::now();
            // (Once a minute everything, in case something changed without a word.)
            let all = due || self.save_failed.is_some() || self.saved.1 != self.playlist.current || self.saved.0.is_none_or(|t| t.elapsed() > Duration::from_secs(60));
            let done = if all { self.save_changes() } else { self.save_place() };
            if let Err(e) = done {
                // It's tried again every few seconds, and said once a minute: closed
                // like this, Gamp would forget what changed.
                if self.save_failed.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                    self.save_failed = Some(Instant::now());
                    log::warn!("the session can't be saved: {e}");
                    self.cant_save("session", &e);
                }
            } else {
                self.save_failed = None;
            }
        }
    }

    /// Somebody closes Gamp: when that would lose something, it asks first.
    pub(crate) fn close(&mut self) {
        match self.try_save() {
            Err(e) if self.proxy.is_some() => {
                log::warn!("the session can't be saved: {e}");
                self.ask(crate::dialog::Ask::Unsaved);
            }
            _ => self.quit = true,
        }
    }

    pub fn save_session(&self) {
        if let Err(e) = self.try_save() {
            log::warn!("the session can't be saved: {e}");
        }
    }

    fn save_place(&self) -> std::io::Result<()> {
        let key = self.playlist.current().map(|e| e.key()).unwrap_or_default();
        let place = Place { row: self.playlist.current, key, position: self.resume_point() };
        std::fs::create_dir_all(&self.data_dir)?;
        gamp_core::store::write_beside(&self.data_dir.join(PLACE), &serde_json::to_vec(&place)?, false)
    }

    /// Everything, when it isn't what was written last.
    fn save_changes(&mut self) -> std::io::Result<()> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut s = self.snapshot();
        let position = std::mem::take(&mut s.position);
        let mut h = DefaultHasher::new();
        serde_json::to_vec(&s)?.hash(&mut h);
        let now = h.finish();
        if self.saved.0.is_none() || self.saved.2 != now || !self.data_dir.join(FILE).exists() {
            s.position = position;
            self.write_all(&s)?;
        }
        self.saved = (Some(Instant::now()), self.playlist.current, now);
        self.save_place()
    }

    pub(crate) fn try_save(&self) -> std::io::Result<()> {
        self.write_all(&self.snapshot())?;
        self.save_place()
    }

    fn snapshot(&self) -> Session {
        let mut windows = BTreeMap::new();
        for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis] {
            if let Some(w) = self.win(k) {
                if w.window.is_some() {
                    windows.insert(name(k).to_owned(), (w.pos.0, w.pos.1, w.visible));
                }
            }
        }
        Session {
            windows,
            units: true,
            double: self.size == 2.0,
            size: self.size,
            on_top: self.on_top,
            speed: self.speed,
            crossfade: self.crossfade,
            crossfade_skips: self.crossfade_skips,
            rg_mode: Some(self.rg.0),
            rg_level: self.rg.1,
            donate_hidden: self.donate_hidden,
            stats_id: if crate::stats::old_gone() { String::new() } else { self.stats_id.clone() },
            stats_told: self.stats_told,
            stats_off: self.stats_off,
            stats_words: self.stats_words,
            volume: self.main.volume,
            balance: self.main.balance,
            shuffle: self.main.shuffle,
            repeat: self.main.repeat,
            eq_on: self.eq.on,
            eq_auto: self.eq.auto,
            preamp: self.eq.preamp,
            bands: self.eq.bands,
            tracks: self
                .playlist
                .entries
                .iter()
                .map(|e| SavedEntry {
                    path: e.url.is_none().then(|| e.path.clone()),
                    url: e.url.clone(),
                    live: e.live,
                    artist: e.artist.clone(),
                    title: e.title.clone(),
                    duration: e.duration,
                    start: e.start,
                    end: e.end,
                    spoken: e.spoken,
                })
                .collect(),
            current: self.playlist.current,
            skin: self.skin_path.clone(),
            modern: self.modern,
            playlist_size: (self.pl.width, self.pl.height),
            library_size: (self.lib.view.width, self.lib.view.height),
            vis_size: (self.drop.width, self.drop.height),
            vis_preset: gamp_vis::PRESETS.iter().position(|p| p.name == self.drop.engine.preset_name()).unwrap_or(0),
            vis_mode: match self.main.vis_mode {
                gamp_ui::vis::VisMode::Analyzer => 0,
                gamp_ui::vis::VisMode::Oscilloscope => 1,
                gamp_ui::vis::VisMode::Off => 2,
            },
            vis_hold: !self.drop.engine.auto,
            time_remaining: self.main.show_remaining,
            shade: (self.main.shade, self.eq.shade, self.pl.shade),
            position: self.resume_point(),
            searches: self.lib.recent.clone().into_iter().collect(),
            lang: self.lang.clone(),
            keys: self.keys.custom.clone(),
            mcp: self.mcp_on,
        }
    }

    fn write_all(&self, s: &Session) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        gamp_core::store::write_beside(&self.data_dir.join(FILE), &serde_json::to_vec_pretty(&s)?, false)
    }

    pub fn load_session(&mut self) -> Option<Session> {
        let s: Session = gamp_core::store::read_kept(&self.data_dir.join(FILE))?;
        self.size = if s.size >= 1.0 { s.size.min(3.0) } else if s.double { 2.0 } else { 1.0 };
        self.on_top = s.on_top;
        self.donate_hidden = s.donate_hidden;
        self.stats_id = s.stats_id.clone();
        self.stats_told = s.stats_told;
        self.stats_off = s.stats_off;
        self.stats_words = s.stats_words;
        self.main.volume = s.volume.clamp(0.0, 1.0);
        self.main.balance = s.balance.clamp(-1.0, 1.0);
        self.eq.volume = self.main.volume;
        self.eq.balance = self.main.balance;
        self.player.set_volume(self.main.volume);
        self.player.set_balance(self.main.balance);
        self.main.shuffle = s.shuffle;
        self.main.repeat = s.repeat;
        self.playlist.shuffle = s.shuffle;
        self.playlist.repeat = s.repeat;
        self.eq.on = s.eq_on;
        self.eq.preamp = s.preamp;
        self.eq.bands = s.bands;
        self.player.set_eq(gamp_audio::EqSettings { on: s.eq_on, preamp: s.preamp, bands: s.bands });
        self.main.show_remaining = s.time_remaining;
        self.speed = if s.speed > 0.0 { s.speed.clamp(0.5, 3.0) } else { 1.0 };
        self.crossfade = s.crossfade.clamp(0.0, 12.0);
        self.crossfade_skips = s.crossfade_skips;
        self.player.set_crossfade(self.crossfade);
        self.rg = (s.rg_mode.unwrap_or(1).min(2), s.rg_level.clamp(-15.0, 15.0));
        gamp_audio::set_replay_gain(self.rg.0, self.rg.1);
        self.lib.recent = s.searches.clone().into_iter().collect();
        self.set_lang(s.lang.clone());
        self.keys = crate::keys::Keys::load(s.keys.clone());
        self.mcp_on = s.mcp;
        self.main.vis_mode = match s.vis_mode {
            1 => gamp_ui::vis::VisMode::Oscilloscope,
            2 => gamp_ui::vis::VisMode::Off,
            _ => gamp_ui::vis::VisMode::Analyzer,
        };
        (self.main.shade, self.eq.shade, self.pl.shade) = s.shade;
        if s.playlist_size.0 > 0 {
            (self.pl.width, self.pl.height) = sane(s.playlist_size);
        }
        if s.library_size.0 > 0 {
            (self.lib.view.width, self.lib.view.height) = sane(s.library_size);
        }
        if s.vis_size.0 > 0 {
            (self.drop.width, self.drop.height) = sane(s.vis_size);
        }
        self.drop.engine.select(s.vis_preset, true);
        self.drop.engine.auto = !s.vis_hold;
        self.modern = s.modern;
        self.load_skin(s.skin.clone().filter(|p| p.exists()));
        // (Still being read, or on a drive that isn't there now: not forgotten.)
        if self.skin_path.is_none() {
            self.skin_path = s.skin.clone();
        }
        let entries: Vec<Entry> = s
            .tracks
            .iter()
            // Files that are missing stay: their drive may just not be connected.
            .filter(|t| t.url.is_some() || t.path.is_some())
            .map(|t| Entry {
                path: t.path.clone().unwrap_or_default(),
                url: t.url.clone(),
                live: t.live,
                artist: if t.url.is_some() { crate::playlist::named(t.artist.clone()) } else { t.artist.clone() },
                title: if t.url.is_some() { crate::playlist::named(t.title.clone()) } else { t.title.clone() },
                duration: t.duration,
                start: t.start,
                end: t.end,
                spoken: t.spoken || t.url.as_deref().is_some_and(crate::longform::spoken_url),
            })
            .collect();
        if !entries.is_empty() {
            self.playlist.set(entries);
            self.playlist.current = s.current.min(self.playlist.entries.len() - 1);
            self.playlist.reshuffle();
            self.sync_playlist();
            self.pl.reveal(self.playlist.current);
            self.update_title();
            // Back where you were: the track loaded, paused at its place
            // (the display shows it), and Play goes on from there.
            // (Written more often than the list; only for the same song.)
            // (Written after the list; an older one is from before an older Gamp was used.)
            let when = |f: &str| std::fs::metadata(self.data_dir.join(f)).and_then(|m| m.modified()).ok();
            let place = std::fs::read(self.data_dir.join(PLACE)).ok().filter(|_| when(PLACE) >= when(FILE)).and_then(|b| serde_json::from_slice::<Place>(&b).ok());
            let place = place.filter(|p| p.row == self.playlist.current && self.playlist.current().is_some_and(|e| e.key() == p.key));
            let position = place.map_or(s.position, |p| p.position);
            log::info!("resume: saved place {position:.1}s in track {}", self.playlist.current);
            if let Some(e) = self.playlist.current().filter(|_| position >= 1.0) {
                self.resume = Some((self.playlist.current, e.path.clone(), e.url.clone(), position));
                self.load_current(false);
                self.reopened = true;
                self.main.blink_on = true;
            }
        }
        self.main.eq_open = s.windows.get("equalizer").is_none_or(|w| w.2);
        self.main.playlist_open = s.windows.get("playlist").is_none_or(|w| w.2);
        Some(s)
    }

    /// Where to pick up next time: where it was to resume, while it isn't
    /// there yet; else the last place heard in the current track (even after
    /// Stop); its start if it's live or was heard to the end.
    fn resume_point(&self) -> f64 {
        let Some(e) = self.playlist.current().filter(|e| !e.live) else { return 0.0 };
        let this = |r: &&(usize, PathBuf, Option<String>, f64)| r.0 == self.playlist.current && r.1 == e.path && r.2 == e.url;
        let at = self.resume.as_ref().filter(this).or(self.heard.as_ref().filter(this)).map_or(0.0, |r| r.3);
        if e.duration.is_some_and(|d| at - e.start > d - 5.0) { 0.0 } else { at }
    }

    /// Puts the windows where they were (if that's still on a screen).
    pub fn place_windows(&mut self, s: &Session) {
        for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis] {
            let Some(&(mut x, mut y, visible)) = s.windows.get(name(k)) else { continue };
            let monitors: Vec<_> = self.win(k).and_then(|w| w.window.as_ref()).map(|w| w.available_monitors().collect()).unwrap_or_default();
            if !s.units && cfg!(target_os = "macos") {
                // Saved in physical pixels of the display it was on.
                let on = monitors.iter().find(|m| {
                    let (p, z) = (m.position(), m.size());
                    x >= p.x && y >= p.y && x < p.x + z.width as i32 && y < p.y + z.height as i32
                });
                let sf = on.map_or(1.0, |m| m.scale_factor());
                (x, y) = ((x as f64 / sf).round() as i32, (y as f64 / sf).round() as i32);
            }
            let on_screen = monitors.iter().any(|m| {
                let (px, py, w, h) = crate::win::monitor_area(m);
                x >= px - 50 && y >= py - 10 && x < px + w - 40 && y < py + h - 20
            });
            if let Some(w) = self.win_mut(k) {
                if on_screen {
                    w.move_to(x, y);
                }
                w.show(visible || k == Kind::Main);
            }
        }
        if self.on_top {
            self.on_top = false;
            self.toggle_on_top();
        }
    }
}
