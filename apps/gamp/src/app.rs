// "Praise him with the sound of the trumpet: praise him with the psaltery and harp." Psalm 150:3 (KJV)
//! The player: its windows (main, equalizer, playlist, pop-up menus),
//! what clicks and keys do, and keeping the audio engine and the windows
//! in step.

use crate::dialog::Ask;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gamp_audio::analysis::{self, Spectrum};
use gamp_audio::{EqSettings, Event as AudioEvent, Input, OutputKind, Player, State};
use gamp_skin::Skin;
use gamp_ui::lang::{tf, tm, tmf};
use gamp_ui::main_window::{self, Control, PlayState};
use gamp_ui::menu::{self, Item};
use gamp_ui::playlist_window::{self as plw, Menu as PlMenu, Mini};
use gamp_ui::vis::VisMode;
use gamp_ui::{eq_window, playlist_window};
use winit::dpi::LogicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::WindowLevel;

use crate::eqf;
use crate::layout::{self, Rect};
use crate::playlist::{self, Entry, Playlist};
use crate::win::Win;

pub const TICK: Duration = Duration::from_millis(33);
/// G-Drop animates at 60 frames a second.
pub const VIS_TICK: Duration = Duration::from_millis(16);
const MARQUEE_STEP: Duration = Duration::from_millis(220);
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Main,
    Eq,
    Playlist,
    Library,
    /// G-Drop, the visualizer.
    Vis,
    /// Jump to File.
    Jump,
    /// File Info.
    Info,
    /// A pop-up menu; the number is its depth (sub-menus are deeper).
    Menu(usize),
}

pub(crate) struct MenuLevel {
    pub(crate) items: Vec<Item>,
    pub(crate) hover: Option<usize>,
    pub(crate) win: Win,
    /// The sub-menu open from this level, by item.
    pub(crate) child_of: Option<usize>,
}

pub(crate) struct Drag {
    kind: Kind,
    start: (f64, f64),
    group: Vec<(Kind, (i32, i32))>,
}

/// The sleep timer fades out over its last this many seconds.
/// Shown while a stream opens, its dots counting up (… then . .. ... again).
const CONNECTING: &str = "CONNECTING";
const LOADING: &str = "LOADING FILES";
/// How long the window waits for files to be read, so a few songs are there at once.
const OPEN_WAIT: Duration = Duration::from_millis(150);

/// Files being read on another thread; dropped, the reading stops.
pub(crate) struct Opening {
    rx: std::sync::mpsc::Receiver<Vec<Entry>>,
    replace: bool,
    /// Playlist files among them (one can turn out empty).
    lists: bool,
    /// Sent from the library, not opened.
    library: bool,
    _wanted: std::sync::Arc<()>,
}
const SEEKING: &str = "SEEKING...";
const NO_DEVICE: &str = "NO SOUND DEVICE";
const SLEEP_FADE: f32 = 30.0;

/// The size choices (right-click › Options › Size).
/// Spoken word's speeds (Playback › Speed).
const SPEEDS: [f32; 8] = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

const SIZES: [(f64, &str); 10] = [
    (1.0, "Normal (100%)"),
    (1.1, "110%"),
    (1.2, "120%"),
    (1.3, "130%"),
    (1.4, "140%"),
    (1.5, "150%"),
    (1.75, "175%"),
    (2.0, "Double (200%)"),
    (2.5, "250%"),
    (3.0, "300%"),
];

#[derive(Default)]
pub(crate) struct Resize {
    pub(crate) start: (f64, f64),
    pub(crate) size: (u32, u32),
    /// Which edges move (G-Drop): -1 left/top, 1 right/bottom, 0 neither.
    pub(crate) dir: (i8, i8),
    /// The window's position when it started (moving the left/top edge).
    pub(crate) origin: (i32, i32),
}

pub struct App {
    pub skin: Skin,
    pub player: Player,
    pub playlist: Playlist,
    pub(crate) ids: HashMap<u64, usize>,
    /// The engine's id of the last track loaded (not queued).
    loaded: Option<u64>,
    /// Songs that couldn't play since the last one that did.
    failed: usize,
    pub main: main_window::View,
    pub eq: eq_window::View,
    pub pl: plw::View,
    pub wins: HashMap<Kind, Win>,
    pub(crate) menus: Vec<MenuLevel>,
    /// A menu went by key: where the pointer rests (None inside: not known yet), until it moves.
    pub(crate) menu_still: Option<Option<(f64, f64)>>,
    /// How big Gamp is drawn: 1.0 (Winamp's own size) to 3.0.
    pub size: f64,
    /// Stop when the playing track ends (Ctrl+V).
    pub stop_after: bool,
    /// The sleep timer (or Shift+V): when playback stops, and over how
    /// many seconds before that it fades out.
    pub sleep_at: Option<(Instant, f32)>,
    /// A seek still on its way: (target, when).
    seek_wait: Option<(f64, Instant)>,
    pub on_top: bool,
    /// The owner of this computer took Donate out of the main menu; it stays under Options.
    pub donate_hidden: bool,
    pub stats_id: String,
    pub stats_told: bool,
    pub stats_off: bool,
    pub stats_words: bool,
    /// The language picked in Options › Language (none: the system's).
    pub lang: Option<String>,
    pub modifiers: ModifiersState,
    /// Keyboard shortcuts, the person's own where changed.
    pub keys: crate::keys::Keys,
    /// AI assistants may control Gamp (MCP); off until turned on.
    pub mcp_on: bool,
    /// The key pressed without Shift or Option's letters (for shortcuts).
    pub bare_key: Option<Key>,
    /// Settings › Keyboard shortcuts: the command waiting for its new key,
    /// and a key another command has (command, key).
    pub key_capture: Option<String>,
    pub key_clash: Option<(String, String)>,
    pub key_note: String,
    pub(crate) drag: Option<Drag>,
    pub(crate) resize: Option<Resize>,
    /// The displays, and where the windows docked to the main window sit
    /// from it; kept for a moment after the displays change.
    docked: (Vec<Rect>, Vec<(Kind, i32, i32)>, Option<Instant>),
    /// The scale of the main window's screen then: on one of another scale the
    /// system makes each window bigger or smaller where it stands.
    docked_scale: f64,
    pub(crate) last_click: Option<(Instant, Kind, i32, i32)>,
    pub(crate) marquee_at: Instant,
    /// What the display showed last tick, to scroll a new text from its start.
    pub(crate) shown: String,
    /// Where the title had scrolled to when a message took its place.
    pub(crate) title_scroll: Option<i32>,
    pub(crate) blink_at: Instant,
    pub(crate) spectrum: Spectrum,
    pub(crate) wave: Vec<f32>,
    pub(crate) spec: Vec<f32>,
    pub(crate) bars: Vec<f32>,
    pub data_dir: PathBuf,
    /// Set when the app should quit.
    pub quit: bool,
    /// The row a playlist drag started on (reordering).
    pub(crate) pl_drag: Option<usize>,
    /// The row last clicked (Shift+click reaches from there), and one of several
    /// selected that was just pressed: let go undragged, it alone is meant.
    pl_anchor: Option<usize>,
    pl_pick: Option<usize>,
    /// Gamp's windows were minimized, all at once.
    minimized: Option<Instant>,
    /// Parts of a row a trackpad has scrolled so far.
    wheel_rest: Option<(Kind, f64)>,
    /// The last song in line was heard to its end.
    ran_out: bool,
    pub(crate) backend: Option<crate::backend::Backend>,
    pub(crate) lib: crate::library::LibState,
    pub(crate) jump: crate::jump::JumpState,
    pub(crate) info: crate::info::InfoState,
    pub(crate) drop: crate::drop::DropState,
    /// The skin file in use (None: the built-in skin).
    pub(crate) skin_path: Option<PathBuf>,
    /// Without one: GAMP Modern, or GAMP Classic.
    pub(crate) modern: bool,
    /// A pasted radio address: play it when the search answers.
    pub(crate) pending_stream: bool,
    /// The song the station says it plays.
    station: Option<String>,
    /// The session couldn't be saved last time: when that was last said.
    pub(crate) save_failed: Option<Instant>,
    /// Files still being read, in the order they were opened.
    pub(crate) opening: std::collections::VecDeque<Opening>,
    pub(crate) open_wait: Duration,
    /// The playlist before each of the last changes that took rows away: ⌘Z, Ctrl+Z.
    undo: Vec<(Vec<Entry>, usize)>,
    /// When files last came from another start of Gamp (see `remote`).
    pub(crate) batch: Option<Instant>,
    /// When to refresh the source list (after a DLNA search).
    pub(crate) pending_refresh: Option<Instant>,
    /// When to ask how a folder scan is going.
    pub(crate) pending_scan: Option<Instant>,
    /// Where the track was when Gamp last closed: (playlist index, what it
    /// plays, seconds). Kept, and saved as the place, until the track is
    /// really there: a stream that's slow to seek, or can't open yet (just
    /// after waking up), doesn't lose it.
    pub(crate) resume: Option<(usize, PathBuf, Option<String>, f64)>,
    /// The last place heard in the current track, kept after Stop, so
    /// Gamp opens again where you were.
    pub(crate) heard: Option<(usize, PathBuf, Option<String>, f64)>,
    /// Waiting, paused, where Gamp last closed (until it plays).
    pub(crate) reopened: bool,
    /// Where long things were left (books, podcasts, mixes).
    pub(crate) places: crate::longform::Places,
    pub(crate) place_saved: Instant,
    /// Options › Playback speed (spoken word), Crossfade (seconds),
    /// ReplayGain (0 off, 1 track, 2 album) and its level (dB).
    pub(crate) speed: f32,
    pub(crate) crossfade: f32,
    /// Next and Previous fade over too (Options › Crossfade).
    pub(crate) crossfade_skips: bool,
    /// What plays is music that may fade: no station, nothing spoken.
    fades: bool,
    pub(crate) rg: (u8, f32),
    /// Scrobbling and Discord.
    pub(crate) social: crate::social::Social,
    /// Files dropped in one go (each arrives as its own event).
    pub(crate) drops: Vec<PathBuf>,
    pub(crate) drop_target: Option<Kind>,
    /// Show the library at start (first run, nothing to play yet).
    pub(crate) lib_open_at_start: bool,
    /// The saved session, waiting for the windows to exist.
    pub(crate) session: Option<crate::session::Session>,
    pub(crate) last_save: Instant,
    /// Counts the skins asked for: the last one wins.
    skin_asked: u64,
    /// When everything was last looked through for a change, the row then, and what was written.
    pub(crate) saved: (Option<Instant>, usize, u64),
    /// Dialogs that are open (Linux: Gamp goes on meanwhile).
    asking: Vec<std::mem::Discriminant<Ask>>,
    /// Another update to ask about when that question is answered.
    ask_next: Option<Ask>,
    /// Work on files, going on beside the windows (see `beside`).
    jobs: Vec<Job>,
    /// Something may have changed: saved at this time.
    pub(crate) save_due: Option<Instant>,
    /// The last click or key: the display keeps up for a while after it,
    /// for what it started and hasn't shown yet (Play, from stopped).
    pub(crate) stirred: Instant,
    /// When the last menu opened (Linux: focus settling isn't Gamp losing it).
    menu_opened: Instant,
    /// The last thing that went wrong, for Report a problem….
    pub(crate) last_error: Option<String>,
    /// Last run's crash, until it's reported.
    pub(crate) crashed: Option<String>,
    /// For dialogs to answer through (macOS opens them after the event).
    pub(crate) proxy: Option<winit::event_loop::EventLoopProxy<crate::backend::UserEvent>>,
    pub(crate) media: Option<crate::media::Media>,
    pub(crate) media_at: Instant,
    pub(crate) update: Option<crate::update::Release>,
    pub(crate) update_rx: Option<std::sync::mpsc::Receiver<crate::update::Msg>>,
    /// `gamp --update`: install a newer version without asking, or quit.
    pub(crate) update_now: bool,
    /// An update is downloading.
    pub(crate) update_coming: bool,
    pub(crate) update_checked: Instant,
    /// When a display message should go away by itself.
    pub(crate) message_until: Option<Instant>,
}

/// Where settings and skins live (the same folder the earlier app used).
#[derive(Debug, PartialEq)]
enum Reports {
    Ask,
    On,
    Off,
}

/// Usage and problem reports: only after a yes. An answer given to buttons
/// with the wrong words is asked for again, once; until then nothing is sent.
fn reports(told: bool, off: bool, words: bool) -> Reports {
    match (told, off) {
        (true, _) if !words => Reports::Ask,
        (_, true) => Reports::Off,
        (true, false) => Reports::On,
        (false, false) => Reports::Ask,
    }
}

/// Asks whether its work is done, and takes the answer; true when it is over.
type Job = Box<dyn FnMut(&mut App) -> bool>;

/// So long the windows wait for work on files, which mostly takes less: then
/// it is as if it were done on the spot. (Tests want to see it done.)
const GRACE: Duration = Duration::from_millis(if cfg!(test) { 3000 } else { 120 });

pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("WINAMP_DATA") {
        return PathBuf::from(d);
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
    let base = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home.join("AppData/Roaming"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"))
    };
    base.join("co.fillinthe.gamp")
}

/// `path` with its ending, put behind the whole name ("Best of Vol. 2"). The
/// dialog didn't ask about that file, so it isn't one that is there.
fn with_ending(path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
        return path;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    (1..).map(|n| path.with_file_name(if n == 1 { format!("{name}.{ext}") } else { format!("{name} ({n}).{ext}") })).find(|p| !p.exists()).expect("a free name")
}

/// Keeps a file in `dir`: beside another of that name ("Name (2)"), never over
/// it. The same one is already kept.
fn keep(dir: &std::path::Path, name: &str, bytes: &[u8]) -> Option<PathBuf> {
    keep_as(dir, name, bytes, |to| gamp_core::store::write_beside(to, bytes, false))
}

fn keep_as(dir: &std::path::Path, name: &str, bytes: &[u8], write: impl Fn(&std::path::Path) -> std::io::Result<()>) -> Option<PathBuf> {
    let _ = std::fs::create_dir_all(dir);
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let to = (1..1000).map(|n| dir.join(if n == 1 { name.to_owned() } else { format!("{stem} ({n}).{ext}") })).find(|p| !p.exists() || std::fs::read(p).is_ok_and(|b| b == bytes))?;
    if !to.exists() {
        write(&to).ok()?;
    }
    Some(to)
}

impl App {
    pub fn new(output: OutputKind, backend: Option<crate::backend::Backend>) -> anyhow::Result<App> {
        // The data folder is normally opened by the backend; without one
        // (tests, or if the server failed) things that read it, like signed
        // media addresses, must not find it missing.
        if backend.is_none() {
            let dir = if cfg!(test) { std::env::temp_dir().join(format!("gamp-test-{}", std::process::id())) } else { data_dir() };
            gamp_core::store::init(dir, None);
        }
        let player = Player::new(output).or_else(|e| {
            log::warn!("no sound output ({e}); playing silently");
            Player::new(OutputKind::Null)
        })?;
        let mut main = main_window::View { volume: 0.8, focused: true, vis_mode: VisMode::Analyzer, title: "GAMP".into(), eq_open: true, playlist_open: true, ..Default::default() };
        main.balance = 0.0;
        player.set_volume(main.volume);
        let eq = eq_window::View { on: true, ..Default::default() };
        let pl = plw::View { width: plw::MIN_WIDTH, height: plw::MIN_HEIGHT + 29 * 2, running: "0:00/0:00".into(), ..Default::default() };
        let mut wins = HashMap::new();
        for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis] {
            wins.insert(k, Win::headless());
        }
        Ok(App {
            skin: Skin::modern_skin(),
            player,
            playlist: Playlist::default(),
            ids: HashMap::new(),
            loaded: None,
            failed: 0,
            main,
            eq,
            pl,
            wins,
            menus: Vec::new(),
            menu_still: None,
            size: 1.0,
            stop_after: false,
            lang: None,
            sleep_at: None,
            seek_wait: None,
            on_top: false,
            donate_hidden: false,
            stats_id: String::new(),
            stats_told: false,
            stats_off: false,
            stats_words: false,
            modifiers: ModifiersState::empty(),
            keys: Default::default(),
            mcp_on: false,
            bare_key: None,
            key_capture: None,
            key_clash: None,
            key_note: String::new(),
            drag: None,
            resize: None,
            docked: Default::default(),
            docked_scale: 0.0,
            last_click: None,
            marquee_at: Instant::now(),
            shown: String::new(),
            title_scroll: None,
            blink_at: Instant::now(),
            spectrum: Spectrum::new(512),
            wave: vec![0.0; 512],
            spec: Vec::new(),
            bars: Vec::new(),
            data_dir: data_dir(),
            quit: false,
            pl_drag: None,
            pl_anchor: None,
            pl_pick: None,
            minimized: None,
            wheel_rest: None,
            ran_out: false,
            drops: Vec::new(),
            drop_target: None,
            backend,
            lib: Default::default(),
            jump: Default::default(),
            info: Default::default(),
            drop: Default::default(),
            skin_path: None,
            modern: true,
            pending_stream: false,
            station: None,
            save_failed: None,
            batch: None,
            pending_refresh: None,
            pending_scan: None,
            resume: None,
            heard: None,
            reopened: false,
            places: crate::longform::Places::load(&data_dir()),
            place_saved: Instant::now(),
            speed: 1.0,
            crossfade: 0.0,
            crossfade_skips: false,
            fades: false,
            rg: (1, 0.0),
            social: crate::social::Social::new(&data_dir()),
            lib_open_at_start: false,
            opening: Default::default(),
            undo: Vec::new(),
            // Tests read what they opened straight away.
            open_wait: if cfg!(test) { Duration::from_secs(60) } else { OPEN_WAIT },
            session: None,
            last_save: Instant::now(),
            skin_asked: 0,
            saved: (None, 0, 0),
            asking: Vec::new(),
            ask_next: None,
            jobs: Vec::new(),
            save_due: None,
            stirred: Instant::now(),
            menu_opened: Instant::now(),
            last_error: None,
            crashed: None,
            proxy: None,
            media: None,
            media_at: Instant::now(),
            update: None,
            update_rx: None,
            update_now: false,
            update_coming: false,
            update_checked: Instant::now(),
            message_until: None,
        })
    }

    // ---- windows --------------------------------------------------------

    pub(crate) fn zoom(&self) -> f64 {
        self.size
    }

    pub(crate) fn logical_size(&self, k: Kind) -> LogicalSize<u32> {
        let z = self.zoom();
        let (w, h) = match k {
            Kind::Main => (main_window::WIDTH, if self.main.shade { main_window::SHADE_HEIGHT } else { main_window::HEIGHT }),
            Kind::Eq => (eq_window::WIDTH, if self.eq.shade { eq_window::SHADE_HEIGHT } else { eq_window::HEIGHT }),
            Kind::Playlist => self.pl.size(),
            // Every window grows with the size setting (Winamp's double
            // size left the library small; bigger is for reading).
            Kind::Library => self.lib.view.size(),
            Kind::Vis => (self.drop.width, self.drop.height),
            Kind::Jump => (gamp_ui::jump_window::WIDTH, gamp_ui::jump_window::HEIGHT),
            Kind::Info => (gamp_ui::info_window::WIDTH, gamp_ui::info_window::height(&self.info.view)),
            Kind::Menu(i) => self.menus.get(i).map(|m| menu::size(&m.items)).unwrap_or((1, 1)),
        };
        LogicalSize::new((w as f64 * z).round() as u32, (h as f64 * z).round() as u32)
    }

    /// Opens the three windows stacked, the way Winamp starts.
    pub fn open_windows(&mut self, el: &ActiveEventLoop) {
        let scale = crate::win::units(el.primary_monitor().map(|m| m.scale_factor()).unwrap_or(1.0));
        // Gamp's first start: a size that suits the screen, and a place where
        // the library fits beside the player on a small one.
        let (mut x, mut y) = ((200.0 * scale) as i32, (160.0 * scale) as i32);
        if let (None, Some(m)) = (&self.session, el.primary_monitor()) {
            let (_, _, w, h) = crate::win::monitor_area(&m);
            let stack = (main_window::HEIGHT + eq_window::HEIGHT) + self.pl.size().1;
            // The library beside it ends on the same line.
            self.lib.view.height = stack;
            self.size = first_size(h as f64 / scale / stack as f64, m.scale_factor(), crate::win::text_scale());
            let (wide, high) = ((main_window::WIDTH + self.lib.view.size().0) as f64 * self.size * scale, stack as f64 * self.size * scale);
            x = x.min(((w as f64 - wide) / 2.0).max(0.0) as i32);
            y = y.min(((h as f64 - high) / 2.0).max(30.0 * scale) as i32);
        }
        let step = |h: u32| (h as f64 * scale * self.zoom()) as i32;
        let positions = [(Kind::Main, y), (Kind::Eq, y + step(main_window::HEIGHT)), (Kind::Playlist, y + step(main_window::HEIGHT) + step(eq_window::HEIGHT))];
        for (k, py) in positions {
            let title = match k {
                Kind::Main => "Gamp",
                Kind::Eq => "Gamp Equalizer",
                _ => "Gamp Playlist",
            };
            let mut w = Win::open(Some(el), title, self.logical_size(k), (x, py), false);
            let visible = match k {
                Kind::Eq => self.main.eq_open,
                Kind::Playlist => self.main.playlist_open,
                _ => true,
            };
            w.show(visible);
            self.wins.insert(k, w);
        }
        // The library opens beside the stack when you ask for it.
        let lx = x + (main_window::WIDTH as f64 * scale * self.zoom()) as i32;
        let mut w = Win::open(Some(el), "Gamp Media Library", self.logical_size(Kind::Library), (lx, y), false);
        w.show(self.lib_open_at_start);
        self.wins.insert(Kind::Library, w);
        // G-Drop opens beside the main window on demand.
        let mut w = Win::open(Some(el), "G-Drop", self.logical_size(Kind::Vis), (lx, y), false);
        w.show(false);
        self.wins.insert(Kind::Vis, w);
        // Jump to File opens over the main window when you press J.
        let mut w = Win::open(Some(el), "Gamp Jump to File", self.logical_size(Kind::Jump), (x + (20.0 * scale) as i32, y + (40.0 * scale) as i32), false);
        w.show(false);
        self.wins.insert(Kind::Jump, w);
        let mut w = Win::open(Some(el), "Gamp File Info", self.logical_size(Kind::Info), (x + (30.0 * scale) as i32, y + (50.0 * scale) as i32), false);
        w.show(false);
        self.wins.insert(Kind::Info, w);
        if let Some(s) = self.session.take() {
            self.place_windows(&s);
        }
        let main_window = self.win(Kind::Main).and_then(|w| w.window.clone());
        self.media = crate::media::Media::start(main_window.as_deref());
        self.lib_start();
    }

    pub fn win_mut(&mut self, k: Kind) -> Option<&mut Win> {
        match k {
            Kind::Menu(i) => self.menus.get_mut(i).map(|m| &mut m.win),
            _ => self.wins.get_mut(&k),
        }
    }

    pub fn win(&self, k: Kind) -> Option<&Win> {
        match k {
            Kind::Menu(i) => self.menus.get(i).map(|m| &m.win),
            _ => self.wins.get(&k),
        }
    }

    /// Which of our windows an OS window id is.
    pub fn kind_of(&self, id: winit::window::WindowId) -> Option<Kind> {
        for (k, w) in &self.wins {
            if w.window.as_ref().is_some_and(|w| w.id() == id) {
                return Some(*k);
            }
        }
        self.menus.iter().position(|m| m.win.window.as_ref().is_some_and(|w| w.id() == id)).map(Kind::Menu)
    }

    pub fn mark(&mut self, k: Kind) {
        if let Some(w) = self.win_mut(k) {
            w.dirty = true;
        }
    }

    pub fn occluded(&mut self, k: Kind, o: bool) {
        if let Some(w) = self.win_mut(k) {
            w.occluded = o;
            w.dirty |= !o;
        }
    }

    /// Uses language `code`, or the system's for none.
    pub fn set_lang(&mut self, code: Option<String>) {
        // Tests read English, whatever the computer's language.
        let system = || if cfg!(test) { "en" } else { sys_locale::get_locale().map_or("en", |l| gamp_ui::lang::matching(&l)) };
        gamp_ui::lang::set(code.as_deref().unwrap_or_else(system));
        self.lang = code;
        self.mark_all();
    }

    fn mark_all(&mut self) {
        for w in self.wins.values_mut() {
            w.dirty = true;
        }
    }

    /// Frame pixels per layout pixel for window `k`: the screen's pixels
    /// per point times the size setting, rounded up to a whole number (a
    /// frame bigger than the window is shrunk to it, which stays sharp).
    /// Letters are drawn from their outlines at that size and lines land
    /// on whole pixels. G-Drop in full screen has only its own pixels: 1×.
    fn frame_scale(&self, k: Kind) -> u32 {
        if k == Kind::Vis && self.drop.fullscreen {
            return 1;
        }
        let sf = self.win(k).and_then(|w| w.window.as_ref()).map_or(1.0, |w| w.scale_factor());
        ((sf * self.zoom() - 0.02).ceil() as u32).clamp(1, 4)
    }

    pub fn redraw(&mut self, k: Kind) {
        let n = self.frame_scale(k);
        if let Some(w) = self.win_mut(k).filter(|w| w.frame.scale != n) {
            w.frame.set_scale(n);
        }
        let (skin, main, eq, pl) = (&self.skin, &self.main, &self.eq, &self.pl);
        match k {
            Kind::Main => {
                if let Some(w) = self.wins.get_mut(&k) {
                    main_window::draw(&mut w.frame, skin, main);
                    w.present();
                }
            }
            Kind::Eq => {
                if let Some(w) = self.wins.get_mut(&k) {
                    eq_window::draw(&mut w.frame, skin, eq);
                    w.present();
                }
            }
            Kind::Playlist => {
                if let Some(w) = self.wins.get_mut(&k) {
                    playlist_window::draw(&mut w.frame, skin, pl);
                    w.present();
                }
            }
            Kind::Library => {
                if let Some(w) = self.wins.get_mut(&k) {
                    self.lib.hots = gamp_ui::library_window::draw(&mut w.frame, &self.skin, &self.lib.view);
                    w.present();
                }
            }
            Kind::Vis => self.drop_redraw(),
            Kind::Jump => self.jump_redraw(),
            Kind::Info => self.info_redraw(),
            Kind::Menu(i) => {
                if let Some(m) = self.menus.get_mut(i) {
                    menu::draw(&mut m.win.frame, skin, &m.items, m.hover);
                    m.win.present();
                }
            }
        }
    }

    pub fn dirty_kinds(&self) -> Vec<Kind> {
        let mut out: Vec<Kind> = self.wins.iter().filter(|(_, w)| w.dirty && w.visible && (!w.occluded || w.refocused)).map(|(k, _)| *k).collect();
        out.extend(self.menus.iter().enumerate().filter(|(_, m)| m.win.dirty).map(|(i, _)| Kind::Menu(i)));
        out
    }

    pub(crate) fn resize_window(&mut self, k: Kind) {
        let size = self.logical_size(k);
        if let Some(w) = self.win_mut(k) {
            w.set_size(size);
        }
    }

    fn rect(&self, k: Kind) -> Option<Rect> {
        let w = self.win(k)?;
        if !w.visible {
            return None;
        }
        let (sw, sh) = w.size_px();
        Some(Rect { x: w.pos.0, y: w.pos.1, w: sw, h: sh })
    }

    pub(crate) fn toggle_window(&mut self, k: Kind) {
        let on = match k {
            Kind::Eq => {
                self.main.eq_open = !self.main.eq_open;
                self.main.eq_open
            }
            Kind::Playlist => {
                self.main.playlist_open = !self.main.playlist_open;
                self.main.playlist_open
            }
            Kind::Library | Kind::Vis => !self.wins.get(&k).is_some_and(|w| w.visible),
            Kind::Jump => return self.jump_toggle(),
            Kind::Info => return if self.info.open { self.info_hide() } else { self.info_show_selected() },
            _ => return,
        };
        if k == Kind::Library && !on {
            (self.key_capture, self.key_clash) = (None, None);
        }
        let before = self.rect(k);
        if let Some(w) = self.wins.get_mut(&k) {
            w.show(on);
        }
        match (on, before) {
            (true, _) => self.attach(k),
            // Closing the equalizer or playlist pulls what was docked under it up.
            (false, Some(r)) if matches!(k, Kind::Eq | Kind::Playlist) => self.shift_below(k, r, -r.h),
            _ => {}
        }
        self.mark(Kind::Main);
    }

    /// A window that opens away from the others docks to the main window's
    /// group: the equalizer right under the main window, the playlist at the
    /// bottom of the stack, the library and G-Drop to the right of it.
    fn attach(&mut self, k: Kind) {
        let Some(me) = self.rect(k) else { return };
        let kinds: Vec<Kind> = Self::DOCKABLE.iter().copied().filter(|o| *o != k && self.rect(*o).is_some()).collect();
        let rects: Vec<Rect> = kinds.iter().filter_map(|o| self.rect(*o)).collect();
        let Some(mi) = kinds.iter().position(|o| *o == Kind::Main) else { return };
        let m = rects[mi];
        let group: Vec<Rect> = layout::docked_group(&rects, mi).into_iter().map(|i| rects[i]).collect();
        // Already docked to the main window's group (and not on top of anything): stay.
        let over = |r: &Rect| me.x < r.right() && r.x < me.right() && me.y < r.bottom() && r.y < me.bottom();
        if group.iter().any(|r| layout::touching(&me, r)) && !rects.iter().any(over) {
            return;
        }
        let (x, y) = match k {
            Kind::Eq => {
                self.shift_below(k, Rect { y: m.bottom(), h: 0, ..m }, me.h);
                (m.x, m.bottom())
            }
            Kind::Playlist => (m.x, group.iter().filter(|r| (r.x - m.x).abs() <= 1).map(Rect::bottom).max().unwrap_or(m.bottom())),
            Kind::Library | Kind::Vis => (layout::beside(&group, me.w, self.screen()), m.y),
            _ => return,
        };
        if let Some(w) = self.wins.get_mut(&k) {
            w.move_to(x, y);
        }
    }

    /// Puts every open window back together, for when some got lost: the
    /// main window fully on a screen, the equalizer and playlist stacked
    /// under it, the library and G-Drop beside them, all in front.
    pub(crate) fn gather(&mut self) {
        let Some(m) = self.rect(Kind::Main) else { return };
        let stack: Vec<Kind> = [Kind::Eq, Kind::Playlist].into_iter().filter(|k| self.rect(*k).is_some()).collect();
        let side: Vec<Kind> = [Kind::Library, Kind::Vis].into_iter().filter(|k| self.rect(*k).is_some()).collect();
        let height = m.h + stack.iter().filter_map(|k| self.rect(*k)).map(|r| r.h).sum::<i32>();
        let screens = self.screens();
        let s = screens.iter().find(|s| s.x <= m.x && m.x < s.right() && s.y <= m.y && m.y < s.bottom()).or(screens.first()).copied();
        let (x, y) = match s {
            Some(s) => (m.x.min(s.right() - m.w).max(s.x), m.y.min(s.bottom() - height).max(s.y)),
            None => (m.x, m.y),
        };
        let mut placed = vec![Kind::Main];
        let mut at = (x, y);
        if let Some(w) = self.wins.get_mut(&Kind::Main) {
            w.move_to(x, y);
        }
        for k in stack {
            at.1 += self.rect(*placed.last().unwrap()).map_or(0, |r| r.h);
            if let Some(w) = self.wins.get_mut(&k) {
                w.move_to(at.0, at.1);
            }
            placed.push(k);
        }
        for k in side {
            let group: Vec<Rect> = placed.iter().filter_map(|k| self.rect(*k)).collect();
            let w = self.rect(k).map_or(0, |r| r.w);
            let bx = layout::beside(&group, w, s);
            if let Some(win) = self.wins.get_mut(&k) {
                win.move_to(bx, y);
            }
            placed.push(k);
        }
        for k in placed {
            if let Some(w) = self.win(k).and_then(|w| w.window.as_ref()) {
                crate::win::order_front(w, self.on_top);
            }
        }
        if let Some(w) = self.win(Kind::Main).and_then(|w| w.window.as_ref()) {
            w.focus_window();
        }
    }

    /// When a display is plugged in, unplugged or changes resolution, the
    /// system can push windows one by one; the ones that were docked to the
    /// main window go back around it, for a couple of seconds while it
    /// settles.
    fn keep_docked(&mut self) {
        let screens = self.screens();
        self.redock(screens);
    }

    fn redock(&mut self, screens: Vec<Rect>) {
        // A full-screen G-Drop gets its own Space, which hides the menu bar
        // and changes the visible area: that's not a display change, and
        // pulling it back beside the main window flips Spaces back and forth.
        if self.drag.is_some() || self.resize.is_some() || screens.is_empty() || self.drop.fullscreen {
            return;
        }
        if screens != self.docked.0 && !self.docked.0.is_empty() {
            self.docked.2 = Some(Instant::now() + Duration::from_secs(2));
        }
        self.docked.0 = screens;
        let Some(m) = self.rect(Kind::Main) else { return };
        let scale = self.win(Kind::Main).map_or(1.0, Win::scale);
        let was = std::mem::replace(&mut self.docked_scale, scale);
        if was != 0.0 && was != scale {
            for (_, dx, dy) in &mut self.docked.1 {
                (*dx, *dy) = ((f64::from(*dx) * scale / was).round() as i32, (f64::from(*dy) * scale / was).round() as i32);
            }
            // Kept there until the new sizes have come.
            self.docked.2 = Some(Instant::now() + Duration::from_secs(2));
        }
        if self.docked.2.is_some_and(|t| Instant::now() < t) {
            for (k, dx, dy) in self.docked.1.clone() {
                if self.rect(k).is_some_and(|r| (r.x, r.y) != (m.x + dx, m.y + dy)) {
                    if let Some(w) = self.wins.get_mut(&k) {
                        w.move_to(m.x + dx, m.y + dy);
                    }
                }
            }
            if self.window_lost() {
                self.gather();
            }
            return;
        }
        self.docked.2 = None;
        let kinds: Vec<Kind> = [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis].into_iter().filter(|k| self.rect(*k).is_some()).collect();
        let rects: Vec<Rect> = kinds.iter().filter_map(|k| self.rect(*k)).collect();
        self.docked.1 = layout::docked_group(&rects, 0).into_iter().skip(1).map(|i| (kinds[i], rects[i].x - m.x, rects[i].y - m.y)).collect();
    }

    /// Whether any open window is off every screen (a display unplugged,
    /// a window dragged away).
    pub(crate) fn window_lost(&self) -> bool {
        let screens = self.screens();
        !screens.is_empty()
            && [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis].into_iter().filter_map(|k| self.rect(k)).any(|r| {
                // Its title bar must show enough to grab.
                !screens.iter().any(|s| r.x < s.right() - 40 && r.right() > s.x + 40 && r.y >= s.y - 10 && r.y < s.bottom() - 20)
            })
    }

    /// Every display, in desktop units; the main one first.
    fn screens(&self) -> Vec<Rect> {
        let Some(w) = self.win(Kind::Main).and_then(|w| w.window.as_ref()) else { return Vec::new() };
        let primary = w.primary_monitor();
        primary.iter().cloned().chain(w.available_monitors().filter(|m| Some(m) != primary.as_ref())).map(|m| {
            let (x, y, w, h) = crate::win::monitor_area(&m);
            Rect { x, y, w, h }
        }).collect()
    }

    /// The display the main window is on, in desktop units.
    fn screen(&self) -> Option<Rect> {
        let m = self.win(Kind::Main)?.window.as_ref()?.current_monitor()?;
        let (x, y, w, h) = crate::win::monitor_area(&m);
        Some(Rect { x, y, w, h })
    }

    /// Moves the windows at or below `from`'s bottom edge by `dy`.
    /// Only windows docked into the same stack as `from` (`k`'s place
    /// before the change) move; one parked elsewhere stays put.
    fn shift_below(&mut self, k: Kind, from: Rect, dy: i32) {
        let stack: Vec<(Kind, Rect)> = Self::DOCKABLE.into_iter().filter(|o| *o != k).filter_map(|o| Some((o, self.rect(o)?))).collect();
        let mut rects: Vec<Rect> = stack.iter().map(|s| s.1).collect();
        rects.push(from);
        let start = if k == Kind::Main { rects.len() - 1 } else { stack.iter().position(|s| s.0 == Kind::Main).unwrap_or(rects.len() - 1) };
        let group = layout::docked_group(&rects, start);
        if !group.contains(&(rects.len() - 1)) {
            return;
        }
        let below: Vec<Kind> = group.into_iter().filter_map(|i| stack.get(i)).filter(|(_, r)| r.y >= from.bottom() - 1).map(|s| s.0).collect();
        for o in below {
            if let Some(w) = self.wins.get_mut(&o) {
                let (x, y) = w.pos;
                w.move_to(x, y + dy);
            }
        }
    }

    /// Rolls a window up to its title bar, or back down. Windows docked
    /// below follow, as in Winamp.
    fn toggle_shade(&mut self, k: Kind) {
        let before = self.rect(k);
        match k {
            Kind::Main => self.main.shade = !self.main.shade,
            Kind::Eq => self.eq.shade = !self.eq.shade,
            Kind::Playlist => self.pl.shade = !self.pl.shade,
            _ => return,
        }
        self.resize_window(k);
        let (Some(before), Some(w)) = (before, self.win(k)) else { return };
        let scale = w.scale();
        let new_h = (self.logical_size(k).height as f64 * scale) as i32;
        // Everything docked directly below moves by the change in height.
        self.shift_below(k, before, new_h - before.h);
    }

    /// Ctrl+D, Winamp's double size: between normal and twice as big.
    fn toggle_double(&mut self) {
        self.set_size(if self.size == 2.0 { 1.0 } else { 2.0 });
    }

    /// ⌘+ / ⌘− (Ctrl on Windows and Linux), as in a browser: 10% a step.
    fn zoom_step(&mut self, steps: i32) {
        let tenths = ((self.size * 10.0).round() as i32 + steps).clamp(10, 30);
        self.set_size(tenths as f64 / 10.0);
        self.say_f("SIZE: {}%", &[&(self.size * 100.0).round()]);
    }

    pub(crate) fn set_size(&mut self, size: f64) {
        let was = std::mem::replace(&mut self.size, size.clamp(1.0, 3.0));
        self.close_menus();
        let top = self.win(Kind::Main).map(|w| w.pos);
        // Those docked to the main window follow; one parked elsewhere stays there.
        let kinds: Vec<Kind> = Self::DOCKABLE.into_iter().filter(|k| self.rect(*k).is_some()).collect();
        let rects: Vec<Rect> = kinds.iter().filter_map(|k| self.rect(*k)).collect();
        let main = kinds.iter().position(|k| *k == Kind::Main);
        let docked: Vec<Kind> = main.map(|m| layout::docked_group(&rects, m).into_iter().map(|i| kinds[i]).collect()).unwrap_or_default();
        // The main window's place and size before, and another's: one beside it stays beside it.
        let before = |k: Kind| main.zip(kinds.iter().position(|o| *o == k)).map(|(m, i)| (rects[m], rects[i]));
        for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis, Kind::Jump, Kind::Info] {
            self.resize_window(k);
        }
        // Keep the stack docked under the main window.
        if let (Some((x, y)), Some(scale)) = (top, self.win(Kind::Main).map(Win::scale)) {
            let mut next = y + (self.logical_size(Kind::Main).height as f64 * scale) as i32;
            for k in [Kind::Eq, Kind::Playlist] {
                let beside = before(k).filter(|(m, r)| docked.contains(&k) && (r.x - m.x).abs() > 1);
                if let (Some((m, r)), Some(m2), Some(r2)) = (beside, self.rect(Kind::Main), self.rect(k)) {
                    // Edge to edge as before; anything else in proportion.
                    let far = |d: i32, main: (i32, i32), own: (i32, i32)| match d {
                        d if (d - main.0).abs() <= 1 => main.1,
                        d if (d + own.0).abs() <= 1 => -own.1,
                        d => (f64::from(d) * self.size / was).round() as i32,
                    };
                    let to = (x + far(r.x - m.x, (m.w, m2.w), (r.w, r2.w)), y + far(r.y - m.y, (m.h, m2.h), (r.h, r2.h)));
                    if let Some(w) = self.wins.get_mut(&k) {
                        w.move_to(to.0, to.1);
                    }
                } else if docked.contains(&k) {
                    if let Some(w) = self.wins.get_mut(&k) {
                        w.move_to(x, next);
                    }
                    next += (self.logical_size(k).height as f64 * scale) as i32;
                }
            }
        }
        // The library and G-Drop stay docked beside the stack.
        for k in [Kind::Library, Kind::Vis] {
            if docked.contains(&k) {
                self.attach(k);
            }
        }
        // Grown past the edge of the screen: back where they can be reached.
        if self.window_lost() {
            self.gather();
        }
        self.mark_all();
    }

    pub(crate) fn toggle_on_top(&mut self) {
        self.on_top = !self.on_top;
        let level = if self.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
        for w in self.wins.values() {
            if let Some(w) = &w.window {
                w.set_window_level(level);
            }
        }
    }

    // ---- playback -------------------------------------------------------

    /// What the audio engine plays for an entry: a file, or a network
    /// track read from the local server (opened on the decoder thread).
    fn input_for(&self, entry: &Entry) -> Result<Input, String> {
        match &entry.url {
            Some(path) => {
                let Some(url) = self.backend.as_ref().map(|b| b.url(path)) else { return Err("no network".into()) };
                let duration = entry.duration.filter(|_| !entry.live);
                Ok(Input::Later(Box::new(move || {
                    let open = move |at: Option<f64>| -> anyhow::Result<Input> {
                        let url = match at {
                            Some(secs) => format!("{url}{}from={secs:.3}", if url.contains('?') { '&' } else { '?' }),
                            None => url.clone(),
                        };
                        let src = crate::stream::HttpSource::open(&url)?;
                        let ext = src.ext().or_else(|| crate::stream::ext_of(&url));
                        // SoundCloud's AAC is HLS fragments joined into one file.
                        let fragmented = ext.as_deref() == Some("m4a") && url.contains("/media/soundcloud/");
                        let start = src.start();
                        Ok(Input::Media { source: Box::new(src), ext, duration, fragmented, start, reopen: None })
                    };
                    let mut input = open(None)?;
                    // Its pieces can be opened from part way: a far seek jumps there.
                    if let Input::Media { fragmented: true, reopen, .. } = &mut input {
                        let open = std::sync::Arc::new(open);
                        *reopen = Some(std::sync::Arc::new(move |secs: f64| open(Some(secs))));
                    }
                    Ok(input)
                })))
            }
            // A network drive that hangs mustn't take the window along: asked on a
            // thread of its own, and after a moment the engine waits for it instead.
            None => {
                let (path, (tx, rx)) = (entry.path.clone(), std::sync::mpsc::channel());
                std::thread::spawn(move || tx.send(Input::file(&path)));
                match rx.recv_timeout(Duration::from_millis(700)) {
                    Ok(r) => r.map_err(|e| e.to_string()),
                    Err(_) => {
                        let path = entry.path.clone();
                        Ok(Input::Later(Box::new(move || Ok(Input::file(&path)?))))
                    }
                }
            }
        }
    }

    pub(crate) fn load_current(&mut self, play: bool) {
        self.load_row(play, false);
    }

    /// Whether going on to `e` by hand fades over from what plays.
    fn fades_to(&self, e: &Entry) -> bool {
        self.crossfade_skips && self.crossfade > 0.0 && self.fades && !e.live && !e.spoken && self.main.state == PlayState::Playing && self.resume.is_none()
    }

    /// Loads the current row; `skip`: by Next or Previous, which can fade.
    fn load_row(&mut self, play: bool, skip: bool) {
        let Some(entry) = self.playlist.current().cloned() else { return };
        // Picked while Shift+V fades the one before out: that was meant for it, not for this one.
        if play && self.sleep_at.is_some_and(|(_, fade)| fade != SLEEP_FADE) {
            self.sleep_at = None;
            self.player.set_volume(self.main.volume);
        }
        // A place kept for another row (taken off the list since) is nothing to this one.
        if self.resume.as_ref().is_some_and(|r| r.0 != self.playlist.current || r.1 != entry.path || r.2 != entry.url) {
            self.resume = None;
        }
        gamp_core::sources::icy::forget();
        self.station = None;
        // The list follows the track that plays, as Winamp's did.
        self.pl.reveal(self.playlist.current);
        self.mark(Kind::Playlist);
        // A seek still on its way was for the track before.
        self.seek_wait = None;
        match self.input_for(&entry) {
            Ok(input) => {
                // Nor is the place in that track this one's (asked for before the next tick).
                if self.resume.is_none() {
                    self.main.elapsed = 0.0;
                }
                if play && entry.url.is_some() {
                    // Until the first sound (cleared on Started); a long mix can take a few seconds.
                    self.main.message = Some(tm(CONNECTING).into());
                    self.message_until = Some(Instant::now() + Duration::from_secs(90));
                }
                self.player.set_next_speed(if entry.spoken { self.speed } else { 1.0 });
                // A long thing picked from its start goes on from where it was left.
                let start = if self.resume.is_none() { self.begins_at(&entry) } else { entry.start };
                let id = if play && skip && self.fades_to(&entry) { self.player.fade_to(input, start, self.crossfade) } else { self.player.load_at(input, play, start) };
                self.ids.insert(id, self.playlist.current);
                self.loaded = Some(id);
                match self.resume.clone() {
                    // The engine opens the track before it takes the seek, so it starts there.
                    Some((i, path, url, at)) if i == self.playlist.current && path == entry.path && url == entry.url => {
                        log::info!("resume: opening track {i} at {at:.1}s");
                        self.player.seek(at);
                        self.seek_wait = Some((at, Instant::now()));
                        if entry.duration.is_some() {
                            self.main.duration = entry.duration;
                        }
                    }
                    _ => {
                        if self.resume.take().is_some() {
                            log::info!("resume: another track was picked");
                        }
                    }
                }
                // An endless stream has no "next"; anything else lines up the next
                // (when it plays: lined up behind a track that can't open, the
                // next would start by itself; Started lines it up later).
                if play && !entry.live {
                    self.queue_after(self.playlist.current);
                }
            }
            Err(e) => self.say_f("CAN'T OPEN: {}", &[&e]),
        }
        self.update_title();
    }

    /// Lines up what follows the current row, when something plays (else the
    /// engine would take it for the song to play).
    pub(crate) fn line_up(&mut self) {
        if self.main.state != PlayState::Stopped || self.player.queued_track().is_some() {
            self.queue_after(self.playlist.current);
        }
    }

    pub(crate) fn queue_after(&mut self, index: usize) {
        self.queue_first(index, self.playlist.after(index));
    }

    /// A book in chapters begins at row `i`: the row it was left in, and the place.
    fn left_in(&self, i: usize) -> Option<(usize, f64)> {
        let first = self.playlist.entries.get(i).filter(|e| e.start == 0.0 && e.end.is_some())?;
        let key = first.file_key();
        let at = self.places.place(&key).filter(|_| crate::longform::keeps_place(first, None))?;
        let holds = |e: &Entry| e.file_key() == key && e.start <= at && e.end.is_none_or(|end| at < end);
        self.playlist.entries.iter().skip(i).position(holds).map(|n| (i + n, at))
    }

    /// A book in chapters was opened: it goes on in the chapter it was left in.
    pub(crate) fn resume_chapter(&mut self) {
        if let Some((i, at)) = self.left_in(self.playlist.current).filter(|(i, _)| *i != self.playlist.current) {
            self.playlist.pick(i);
            let e = &self.playlist.entries[i];
            self.resume = Some((i, e.path.clone(), e.url.clone(), at));
        }
    }

    /// Where an entry starts: a long thing goes on from where it was left.
    fn begins_at(&self, e: &Entry) -> f64 {
        // (A place in a later chapter is no place in the first one.)
        let place = || self.places.place(&e.file_key()).filter(|at| crate::longform::keeps_place(e, None) && e.end.is_none_or(|end| *at < end));
        if e.start == 0.0 { place().unwrap_or(0.0) } else { e.start }
    }

    /// Lines up row `next` to play after row `index`, or the first one after
    /// it that can be opened. False when nothing is lined up.
    fn queue_first(&mut self, index: usize, mut next: Option<usize>) -> bool {
        if self.stop_after {
            return false;
        }
        for _ in 0..self.playlist.entries.len() {
            let Some(row) = next else { return false };
            // A book that comes up after something else goes on in its chapter.
            let other = |e: &Entry| self.playlist.entries.get(index).is_some_and(|p| p.file_key() != e.file_key());
            let left = self.left_in(row).filter(|_| !self.playlist.shuffle && self.playlist.entries.get(row).is_some_and(other));
            let row = left.map_or(row, |l| l.0);
            let Some(entry) = self.playlist.entries.get(row).cloned() else { return false };
            if entry.live {
                return false;
            }
            // The next part of the same file: it's already what plays on.
            if self.playlist.entries.get(index).is_some_and(|e| e.runs_into(&entry)) {
                return false;
            }
            let key = format!("{row} {}", entry.key());
            if let Some(id) = self.player.is_queued(&key) {
                self.ids.insert(id, row);
                return true;
            }
            match self.input_for(&entry) {
                Ok(input) => {
                    let spoken = entry.spoken || self.playlist.entries.get(index).is_some_and(|e| e.spoken);
                    self.player.set_crossfade(if spoken { 0.0 } else { self.crossfade });
                    self.player.set_next_speed(if entry.spoken { self.speed } else { 1.0 });
                    // On Repeat it begins again, not where it was gone on with.
                    let again = self.playlist.entries.get(index).is_some_and(|e| e.file_key() == entry.file_key());
                    let id = self.player.queue_as(key, input, if again { entry.start } else { left.map_or_else(|| self.begins_at(&entry), |l| l.1) });
                    self.ids.insert(id, row);
                    return true;
                }
                // Missing (deleted, or its drive isn't connected): skipped.
                Err(e) => log::warn!("skipping row {}: {e}", row + 1),
            }
            next = self.playlist.after(row);
        }
        false
    }

    pub(crate) fn update_title(&mut self) {
        self.main.title = match self.playlist.current() {
            Some(e) => {
                let len = e.duration.map(|d| format!(" ({})", clock(d))).unwrap_or_default();
                let on_air = self.station.as_ref().map(|t| format!(" - {t}")).unwrap_or_default();
                format!("{}. {}{}{}", self.playlist.current + 1, e.display(), on_air, len)
            }
            None => "GAMP".into(),
        };
        self.main.scroll = 0;
        self.title_scroll = None;
        self.sync_playlist();
        self.mark(Kind::Main);
    }

    /// Copies the play queue into the playlist window's view.
    pub(crate) fn sync_playlist(&mut self) {
        if self.jump.open {
            self.jump_filter();
        }
        self.pl.tracks = self.playlist.entries.iter().map(|e| plw::Track { title: e.display(), length: e.duration.map(clock).unwrap_or_default() }).collect();
        self.pl.current = (!self.playlist.entries.is_empty()).then_some(self.playlist.current);
        self.pl.selected.retain(|i| *i < self.playlist.entries.len());
        self.pl.top = self.pl.top.min(self.pl.max_top());
        let total: f64 = self.playlist.entries.iter().filter_map(|e| e.duration).sum();
        let sel: f64 = self.pl.selected.iter().filter_map(|i| self.playlist.entries.get(*i)?.duration).sum();
        self.pl.running = format!("{}/{}", clock(sel), clock(total));
        self.mark(Kind::Playlist);
    }

    /// False when they brought no rows (a skin, a preset, nothing playable).
    /// Files are read on another thread: a big folder, or a slow drive, takes
    /// its time without holding up the window (see `open_poll`).
    pub fn open_files(&mut self, paths: Vec<PathBuf>, replace: bool) -> bool {
        // Whole paths: `gamp song.mp3` is kept, and next time started from elsewhere.
        let paths: Vec<PathBuf> = paths.into_iter().map(|p| std::path::absolute(&p).unwrap_or(p)).collect();
        if let Some(skin) = paths.iter().find(|p| p.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "wsz" | "zip"))) {
            self.load_skin(Some(skin.clone()));
            return false;
        }
        if let Some(eq) = paths.iter().find(|p| p.extension().is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "eqf" | "q1"))) {
            self.import_presets(&eq.clone());
            return false;
        }
        if replace {
            self.opening.clear();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let wanted = std::sync::Arc::new(());
        let still = std::sync::Arc::downgrade(&wanted);
        let lists = paths.iter().any(|p| playlist::is_list(p));
        std::thread::spawn(move || {
            let mut entries = Vec::new();
            for p in &paths {
                if playlist::is_list(p) {
                    entries.extend(playlist::read_list(p).into_iter().take_while(|_| still.strong_count() > 0).map(Self::listed_entry));
                } else {
                    entries.extend(playlist::expand(std::slice::from_ref(p)).iter().take_while(|_| still.strong_count() > 0).flat_map(|p| crate::longform::entries(p)));
                }
            }
            let _ = tx.send(entries);
            crate::backend::wake();
        });
        let first = self.opening.is_empty();
        let ready = if first { rx.recv_timeout(self.open_wait) } else { Err(std::sync::mpsc::RecvTimeoutError::Timeout) };
        match ready {
            Ok(entries) => self.opened(entries, replace, lists),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                self.opening.push_back(Opening { rx, replace, lists, library: false, _wanted: wanted });
                true
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => false,
        }
    }

    /// Songs from the library that are read from their files first: in the same
    /// queue as opened files, so what was chosen last wins.
    pub(crate) fn read_for_library(&mut self, work: impl FnOnce() -> Vec<Entry> + Send + 'static, enqueue: bool) {
        if !enqueue {
            self.opening.clear();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            crate::backend::wake();
        });
        let ready = if self.opening.is_empty() { rx.recv_timeout(self.open_wait) } else { Err(std::sync::mpsc::RecvTimeoutError::Timeout) };
        match ready {
            Ok(entries) => self.lib_sent(entries, enqueue),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => self.opening.push_back(Opening { rx, replace: !enqueue, lists: false, library: true, _wanted: Default::default() }),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {}
        }
    }

    /// Takes in the files that have been read, in the order they were opened.
    fn open_poll(&mut self) {
        use std::sync::mpsc::TryRecvError;
        while let Some(o) = self.opening.front() {
            let (entries, replace, lists, library) = match o.rx.try_recv() {
                Ok(entries) => (entries, o.replace, o.lists, o.library),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => (Vec::new(), false, false, false),
            };
            self.opening.pop_front();
            if library {
                self.lib_sent(entries, !replace);
            } else {
                self.opened(entries, replace, lists);
            }
        }
        let shown = self.main.message.as_deref() == Some(tm(LOADING));
        if !self.opening.is_empty() && self.main.message.is_none() {
            self.main.message = Some(tm(LOADING).into());
            self.mark(Kind::Main);
        } else if self.opening.is_empty() && shown {
            self.main.message = None;
            self.mark(Kind::Main);
        }
    }

    fn opened(&mut self, entries: Vec<Entry>, replace: bool, lists: bool) -> bool {
        if entries.is_empty() {
            if lists {
                self.say("EMPTY PLAYLIST");
            }
            return false;
        }
        self.place_entries(entries, replace);
        true
    }

    /// New rows: in place of the playlist (and playing), or after it.
    pub(crate) fn put_entries(&mut self, entries: Vec<Entry>, replace: bool) {
        if replace {
            self.opening.clear();
        } else if !self.opening.is_empty() {
            // After the files opened before them.
            let (tx, rx) = std::sync::mpsc::channel();
            let _ = tx.send(entries);
            return self.opening.push_back(Opening { rx, replace, lists: false, library: false, _wanted: Default::default() });
        }
        self.place_entries(entries, replace);
    }

    fn place_entries(&mut self, entries: Vec<Entry>, replace: bool) {
        self.changed(); // (they may have come late, long after the click)
        // Song after song played from the library: each a list of one, which
        // mustn't push out the one somebody put together.
        // Added to a list, it is a step of its own: undoing an earlier one mustn't take it away.
        if !replace || self.playlist.entries.len() > 1 || self.undo.is_empty() {
            self.keep_for_undo();
        }
        if replace || self.playlist.entries.is_empty() {
            self.playlist.set(entries);
            self.resume_chapter();
            self.sync_playlist();
            self.load_current(true);
        } else {
            self.playlist.append(entries);
            self.sync_playlist();
            // Something new after the current track: line it up.
            self.line_up();
        }
    }

    /// A playlist line as a queue entry: a file is read for its tags; a
    /// link to this app's own server is kept as it is (the session saves
    /// the same `/media/...` paths); any other address plays through the
    /// server like a pasted stream, so saved station lists work.
    pub(crate) fn listed_entry(l: playlist::Listed) -> Entry {
        match l {
            playlist::Listed::File(p) => Entry::read(&p),
            playlist::Listed::Part { path, start, end, title } => {
                let mut e = Entry::read(&path);
                let file_len = e.duration;
                e.duration = end.or(file_len).map(|x| x - start);
                (e.start, e.end) = (start, end);
                match title.split_once(" - ") {
                    _ if title.is_empty() => {}
                    Some((a, t)) => (e.artist, e.title) = (a.trim().to_owned(), t.trim().to_owned()),
                    None => (e.artist, e.title) = (String::new(), title),
                }
                // One of its own chapters: that knows more.
                let same = |a: Option<f64>, b: Option<f64>| match (a, b) {
                    (Some(a), Some(b)) => (a - b).abs() < 0.01,
                    (a, b) => a.is_none() && b.is_none(),
                };
                crate::longform::entries(&path).into_iter().find(|c| same(Some(c.start), Some(start)) && same(c.end, end)).unwrap_or(e)
            }
            playlist::Listed::Link { url, title, duration } => {
                let title = playlist::named(title);
                let (media, live) = match gamp_core::sources::own_media_path(&url) {
                    Some(path) => (path.clone(), path.starts_with("/media/remote/radio/")),
                    None => gamp_core::sources::link_media_url(&url),
                };
                let (artist, title) = match title.split_once(" - ") {
                    Some((a, t)) if !live => (a.trim().to_owned(), t.trim().to_owned()),
                    _ => (String::new(), title),
                };
                let mut e = Entry::remote(media, title, artist, duration, live);
                e.spoken = e.url.as_deref().is_some_and(crate::longform::spoken_url);
                e
            }
        }
    }

    pub fn load_skin(&mut self, path: Option<PathBuf>) {
        self.skin_asked += 1;
        let Some(p) = path else {
            self.skin = if self.modern { Skin::modern_skin() } else { Skin::default_skin() };
            self.skin_path = None;
            return self.mark_all();
        };
        let (asked, file) = (self.skin_asked, p.clone());
        let read = move || -> anyhow::Result<(Vec<u8>, Skin)> {
            // (A backup.zip opened by mistake can be gigabytes.)
            anyhow::ensure!(std::fs::metadata(&file)?.len() <= 64 << 20, "too big");
            let b = std::fs::read(&file)?;
            let s = Skin::from_wsz(&b, &Skin::default_skin())?;
            Ok((b, s))
        };
        self.soon(read, move |app, r| {
            if app.skin_asked != asked {
                return; // another was chosen meanwhile
            }
            match r {
                Ok((bytes, s)) => {
                    app.skin = s;
                    // Kept, so it is in the Skins menu next time, and that copy remembered.
                    let dir = app.data_dir.join("skins");
                    let ours = p.starts_with(&dir) || p.starts_with(app.data_dir.join(crate::library::MUSEUM_DIR));
                    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    app.skin_path = Some(if ours { p } else { keep(&dir, &name, &bytes).unwrap_or(p) });
                    app.mark_all();
                }
                Err(e) => app.say_f("NOT A SKIN: {}", &[&e]),
            }
        });
    }

    fn pick_files(&mut self, replace: bool) {
        self.ask(Ask::OpenFiles { replace });
    }

    fn pick_folder(&mut self, replace: bool) {
        self.ask(Ask::OpenFolder { replace });
    }

    /// Opens a dialog; its answer arrives in `answered`.
    pub(crate) fn ask(&mut self, ask: Ask) {
        let data = self.data_dir.clone();
        #[cfg(target_os = "macos")]
        if let Some(proxy) = self.proxy.clone() {
            // (Clicks that waited while Gamp was held up: one question is enough.)
            if matches!(ask, Ask::Unsaved) {
                let kind = std::mem::discriminant(&ask);
                if self.asking.contains(&kind) {
                    return;
                }
                self.asking.push(kind);
            }
            dispatch2::DispatchQueue::main().exec_async(move || {
                let _ = proxy.send_event(crate::backend::UserEvent::Dialog(crate::dialog::run(ask, &data)));
            });
            return;
        }
        // On Linux the dialog is another program's: waiting for it here would freeze Gamp.
        // So would a question on Windows, and at the first start nobody could
        // see it: Windows shows it once nothing is left to draw, and Gamp's
        // windows can't draw while it waits here.
        #[cfg(not(target_os = "macos"))]
        if let Some(proxy) = self.proxy.clone().filter(|_| cfg!(not(windows)) || ask.is_question()) {
            let kind = std::mem::discriminant(&ask);
            if !self.asking.contains(&kind) {
                self.asking.push(kind);
                std::thread::spawn(move || proxy.send_event(crate::backend::UserEvent::Dialog(crate::dialog::run(ask, &data))));
                #[cfg(windows)]
                self.question_later();
            } else if matches!(ask, Ask::Update(_)) {
                self.ask_next = Some(ask);
            }
            return;
        }
        let answer = crate::dialog::run(ask, &data);
        self.answered(answer);
    }

    /// At start: tells about usage and problem reports once, then sends
    /// the day's count (and last time's crash) unless they're off.
    pub(crate) fn stats_start(&mut self) {
        if !self.stats_id.is_empty() {
            // 0.3.30 kept a row per install: no longer, so it goes. The id
            // stays in the session until the server has erased it.
            let id = self.stats_id.clone();
            std::thread::spawn(move || crate::stats::forget_old(&id));
        }
        match reports(self.stats_told, self.stats_off, self.stats_words || !cfg!(windows)) {
            Reports::Ask => self.ask(Ask::Stats),
            Reports::On => self.reports_go(),
            Reports::Off => {}
        }
    }

    fn reports_go(&mut self) {
        crate::stats::opened(gamp_ui::lang::code());
        if let Some(e) = self.crashed.take() {
            crate::stats::problem(&e, None);
        }
    }

    /// A problem the person saw (English), when reports are on.
    pub(crate) fn problem(&self, message: &str, why: Option<String>) {
        if reports(self.stats_told, self.stats_off, self.stats_words || !cfg!(windows)) == Reports::On {
            crate::stats::problem(message, why);
        }
    }

    /// Delete my data: everything in Gamp's folder (settings, sign-ins,
    /// playlists, skins, caches) and anything 0.3.30 sent, then quits. The
    /// reports server keeps nothing that says who sent what.
    fn forget_everything(&mut self) {
        crate::stats::forget_old(&self.stats_id);
        gamp_core::vault::forget();
        gamp_core::forget_old_data(&self.data_dir);
        if std::fs::remove_dir_all(&self.data_dir).is_err() && self.data_dir.exists() {
            // Something held a file open: show the folder so it can go by hand.
            crate::backend::open_in_browser(&crate::media::file_url(&self.data_dir));
        }
        std::process::exit(0);
    }

    pub(crate) fn answered(&mut self, a: crate::dialog::Answer) {
        self.asking.retain(|k| *k != std::mem::discriminant(&a.ask));
        let first = a.paths.first().cloned();
        match a.ask {
            Ask::OpenFiles { replace } | Ask::OpenFolder { replace } if !a.paths.is_empty() => drop(self.open_files(a.paths, replace)),
            Ask::PlaylistFile if first.is_some() => drop(self.open_files(a.paths, true)),
            Ask::SkinFile => {
                if let Some(f) = first {
                    self.load_skin(Some(f));
                }
            }
            Ask::PresetFile => {
                if let Some(f) = first {
                    self.import_presets(&f);
                }
            }
            Ask::MusicFolder => {
                if let Some(dir) = first {
                    self.lib_add_folder(dir.to_string_lossy().into_owned());
                }
            }
            Ask::SavePlaylist => {
                if let Some(path) = first {
                    self.playlist_saved(path);
                }
            }
            Ask::SavePreset => {
                if let Some(path) = first {
                    self.preset_saved(path);
                }
            }
            Ask::Update(_) if a.yes => self.update_install(),
            Ask::Update(_) if self.ask_next.is_some() => {
                if let Some(ask) = self.ask_next.take() {
                    self.ask(ask);
                }
            }
            Ask::Stats => {
                self.stats_told = true;
                self.stats_off = !a.yes;
                self.stats_words = true;
                if a.yes {
                    self.reports_go();
                }
            }
            Ask::Forget if a.yes => self.forget_everything(),
            Ask::Unsaved if a.yes => self.quit = true,
            // Nothing to show it with: no answer, so nothing is taken for one.
            Ask::Unasked(ask) => {
                self.asking.retain(|k| *k != std::mem::discriminant(&*ask));
                if matches!(*ask, Ask::Unsaved) {
                    self.quit = true; // (or Gamp could never be closed)
                } else if !matches!(*ask, Ask::Stats) {
                    self.say("CAN'T ASK: INSTALL ZENITY");
                }
            }
            _ => {}
        }
        self.mark_all();
    }

    pub(crate) fn play(&mut self) {
        match self.player.status().state {
            State::Paused => self.player.play(),
            // Play while playing pauses (Winamp restarted the track).
            State::Playing => self.player.pause(),
            State::Stopped => {
                if self.playlist.entries.is_empty() {
                    self.pick_files(true);
                } else if self.player.status().track.is_some_and(|t| self.ids.get(&t) == Some(&self.playlist.current)) && self.part_start() == 0.0 {
                    // (What the engine holds may have left the list since.)
                    // (Stopped, the engine is at the file's start: a part's is elsewhere.)
                    self.player.play();
                } else {
                    self.load_current(true);
                }
            }
        }
    }

    /// Stop, by hand: also lets go of a place Gamp reopened at.
    pub(crate) fn stop(&mut self) {
        self.seek_wait = None;
        self.resume = None;
        self.reopened = false;
        self.player.stop();
    }

    pub(crate) fn pause(&mut self) {
        match self.player.status().state {
            State::Playing => self.player.pause(),
            State::Paused => self.player.play(),
            State::Stopped => {}
        }
    }

    pub(crate) fn step(&mut self, forward: bool) {
        self.failed = 0;
        // What is heard was taken off the list: the current row is the one after it.
        let removed = self.player.status().track.is_some_and(|id| !self.old_news(id) && !self.ids.contains_key(&id));
        if forward && removed && self.main.state != PlayState::Stopped {
            return self.load_row(true, true);
        }
        let play = self.main.state != PlayState::Stopped;
        if self.go(forward, play, true) && !play {
            self.player.stop(); // loaded, it would count as paused, and the next Next would play
        }
    }

    /// To the next (or previous) row; playing, past the ones that are missing. False,
    /// and what plays goes on, when there is none.
    fn go(&mut self, forward: bool, play: bool, skip: bool) -> bool {
        let was = self.playlist.current;
        let mut why = None;
        for _ in 0..self.playlist.entries.len() {
            if !(if forward { self.playlist.next() } else { self.playlist.previous() }) {
                break;
            }
            match self.playlist.current().map(|e| self.input_for(e)) {
                Some(Err(e)) if play => why = Some(e),
                _ => {
                    // A book after something else goes on in its chapter, as when it comes up by itself.
                    let file = |i: usize| self.playlist.entries.get(i).map(Entry::file_key);
                    if forward && play && !self.playlist.shuffle && file(was) != file(self.playlist.current) {
                        self.resume_chapter();
                    }
                    self.load_row(play, skip);
                    return true;
                }
            }
        }
        self.playlist.current = was;
        if let Some(e) = why {
            self.say_f("CAN'T OPEN: {}", &[&e]);
        }
        false
    }

    pub(crate) fn play_index(&mut self, i: usize) {
        // The track Gamp reopened on, picked: it goes on from its place.
        if i == self.playlist.current && self.reopened && self.player.status().state == State::Paused {
            return self.player.play();
        }
        self.failed = 0;
        if i < self.playlist.entries.len() {
            self.playlist.pick(i);
            self.load_current(true);
        }
    }

    pub(crate) fn seek_by(&mut self, secs: f64) {
        // From where the last one goes, which may not be there yet: three times 30 s is 90.
        let from = self.seek_wait.map_or(self.main.elapsed, |w| w.0 - self.part_start());
        self.seek((from + secs).max(0.0));
    }

    /// Where the current playlist row begins in its file.
    pub(crate) fn part_start(&self) -> f64 {
        self.playlist.current().map(|e| e.start).unwrap_or(0.0)
    }

    /// A track from before the last one loaded: the engine names it until it
    /// gets to the new one. It says nothing about where the list is now.
    fn old_news(&self, id: u64) -> bool {
        self.loaded.is_some_and(|loaded| id < loaded)
    }

    /// Which row is heard, and how far into it: a file split into parts
    /// (CUE tracks, chapters) plays on from one part into the next.
    pub(crate) fn heard_part(&self, s: &gamp_audio::Status) -> Option<(usize, f64)> {
        let mut i = *self.ids.get(&s.track.filter(|id| !self.old_news(*id))?)?;
        for _ in 0..self.playlist.entries.len() {
            let e = self.playlist.entries.get(i)?;
            match self.playlist.after(i) {
                Some(n) if e.end.is_some_and(|end| s.position >= end) && self.playlist.entries.get(n).is_some_and(|x| e.runs_into(x)) => i = n,
                _ => break,
            }
        }
        // A part picked by hand (not its file's first) can be behind.
        let e = self.playlist.entries.get(i)?;
        Some((i, s.position - e.start))
    }

    /// A seek, in the current row's time; a slow one (far into a long
    /// stream) shows SEEKING... until it lands.
    pub(crate) fn seek(&mut self, secs: f64) {
        let secs = secs + self.part_start();
        // A place picked by hand replaces the one Gamp reopened at.
        if self.resume.take().is_some() {
            log::info!("resume: a new place was picked ({secs:.1}s)");
        }
        self.player.seek(secs);
        if self.player.status().format.is_some_and(|f| f.seekable) {
            self.seek_wait = Some((secs, Instant::now()));
        }
    }

    fn seek_tick(&mut self) {
        let Some((to, at)) = self.seek_wait else { return };
        let s = self.player.status();
        let waited = at.elapsed();
        let landed = (s.position - to).abs() < 2.0 && s.track.is_some();
        if landed || waited > Duration::from_secs(60) {
            self.seek_wait = None;
            if self.main.message.as_deref() == Some(tm(SEEKING)) {
                self.main.message = None;
                self.mark(Kind::Main);
            }
        } else if waited > Duration::from_millis(600) && self.main.message.is_none() {
            self.main.message = Some(tm(SEEKING).into());
            self.mark(Kind::Main);
        }
    }

    pub(crate) fn set_volume(&mut self, v: f32, say: bool) {
        self.main.volume = v.clamp(0.0, 1.0);
        self.eq.volume = self.main.volume;
        self.player.set_volume(self.main.volume);
        if say {
            self.main.message = Some(tmf("VOLUME: {}%", &[&(self.main.volume * 100.0).round()]));
        }
        self.mark(Kind::Main);
        self.mark(Kind::Eq);
    }

    fn set_balance(&mut self, b: f32, say: bool) {
        self.main.balance = b.clamp(-1.0, 1.0);
        self.eq.balance = self.main.balance;
        self.player.set_balance(self.main.balance);
        if say {
            let pct = (b.abs() * 100.0).round();
            self.main.message = Some(if pct == 0.0 { tm("BALANCE: CENTER").into() } else { tmf(if b < 0.0 { "BALANCE: {}% LEFT" } else { "BALANCE: {}% RIGHT" }, &[&pct]) });
        }
        self.mark(Kind::Main);
        self.mark(Kind::Eq);
    }

    fn apply_eq(&mut self) {
        self.player.set_eq(EqSettings { on: self.eq.on, preamp: self.eq.preamp, bands: self.eq.bands });
        self.mark(Kind::Eq);
    }

    fn set_shuffle(&mut self, on: bool) {
        self.main.shuffle = on;
        self.playlist.shuffle = on;
        self.playlist.reshuffle();
        self.reordered();
        self.mark(Kind::Main);
    }

    fn set_repeat(&mut self, on: bool) {
        self.main.repeat = on;
        self.playlist.repeat = on;
        self.reordered();
        self.mark(Kind::Main);
    }

    fn poll_audio(&mut self) {
        while let Ok(e) = self.player.events().try_recv() {
            match e {
                AudioEvent::Started { id, .. } if self.old_news(id) => {}
                AudioEvent::Started { id, format } => {
                    self.failed = 0;
                    self.ran_out = false;
                    self.fades = self.ids.get(&id).and_then(|i| self.playlist.entries.get(*i)).is_some_and(|e| !e.live && !e.spoken);
                    if !format.seekable {
                        // It can't be taken to a place: it plays from where it is.
                        self.seek_wait = None;
                        self.resume = None;
                    }
                    if let Some(&i) = self.ids.get(&id) {
                        if self.playlist.current != i {
                            self.pl.reveal(i);
                            self.mark(Kind::Playlist);
                        }
                        self.playlist.current = i;
                        self.update_title();
                        self.queue_after(i);
                    }
                    self.main.kbps = format.kbps;
                    self.main.khz = Some((format.rate as f32 / 1000.0).round() as u32);
                    self.main.stereo = Some(format.channels >= 2);
                    self.main.duration = self.part_length(format.duration);
                    if self.main.message.as_ref().is_some_and(|m| m.starts_with(tm(CONNECTING))) {
                        self.main.message = None;
                        self.message_until = None;
                    }
                }
                AudioEvent::Finished { .. } => {
                    self.seek_wait = None;
                    // (The next one, when it is lined up, says Started right after.)
                    self.ran_out = !self.stop_after;
                    if std::mem::take(&mut self.stop_after) {
                        self.say("STOPPED AFTER THE TRACK");
                    }
                }
                AudioEvent::Error { id, message } => {
                    log::warn!("playback: {message}");
                    // The playing track, or the one lined up behind it.
                    let next = self.player.queued_track() == Some(id);
                    if let Some(i) = self.ids.get(&id).copied().filter(|i| next || *i == self.playlist.current) {
                        let kind = self.playlist.entries.get(i).map(|e| match &e.url {
                            Some(u) if e.path.as_os_str().is_empty() => crate::stream::ext_of(u).unwrap_or_default(),
                            _ => e.path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default(),
                        });
                        self.problem("CAN'T PLAY: {}", Some(crate::stats::why(&message, kind.as_deref())));
                        let message = crate::stats::shown(message);
                        // Repeating a list where nothing can play (the network is down,
                        // say): once through it, not round and round.
                        self.failed += 1;
                        let give_up = self.failed >= self.playlist.entries.len();
                        if next && i != self.playlist.current {
                            // The one after it follows instead.
                            if !give_up {
                                self.queue_after(i);
                            }
                            self.say_f("CAN'T PLAY: {}", &[&message]);
                            continue;
                        }
                        self.seek_wait = None;
                        // Said even when the next track takes over, so a skip isn't a mystery.
                        // The track Gamp reopened on stays (Play tries it again, at its place).
                        if self.resume.is_none() && !give_up {
                            self.go(true, true, true);
                        }
                        self.say_f("CAN'T PLAY: {}", &[&message]);
                    }
                }
            }
            self.mark(Kind::Main);
        }
        let s = self.player.status();
        let state = match s.state {
            State::Playing => PlayState::Playing,
            State::Paused => PlayState::Paused,
            // Reopened where it was, still opening (a stream takes a moment):
            // it shows paused at that place from the start.
            State::Stopped if self.reopened && self.resume.is_some() => PlayState::Paused,
            State::Stopped => PlayState::Stopped,
        };
        // The next part of a file playing on: it becomes the current row.
        let part = self.heard_part(&s);
        // "Stop after current track", and the file goes on with its next part.
        if self.stop_after && state == PlayState::Playing && part.is_some_and(|(i, _)| i != self.playlist.current) {
            self.stop_after = false;
            self.stop();
            return self.say("STOPPED AFTER THE TRACK");
        }
        if let Some((i, _)) = part.filter(|(i, _)| *i != self.playlist.current && state != PlayState::Stopped) {
            self.playlist.current = i;
            self.update_title();
            self.pl.reveal(i);
            self.queue_after(i);
        }
        let start = self.part_start();
        let elapsed = match &self.resume {
            Some(r) if s.track.is_none() => r.3 - start,
            _ => part.map_or(s.position - start, |p| p.1),
        };
        if state != self.main.state || (elapsed as u64) != (self.main.elapsed as u64) {
            self.mark(Kind::Main);
            self.pl.mini_time = if state == PlayState::Stopped { String::new() } else { format!("{:>5}", clock(elapsed)) };
            self.mark(Kind::Playlist);
        }
        self.main.state = state;
        self.main.elapsed = elapsed;
        self.long_tick(&s);
        // The end, and a radio station comes next: it can't be lined up ahead, so it's started now.
        if state == PlayState::Stopped && std::mem::take(&mut self.ran_out) {
            let next = self.playlist.after(self.playlist.current);
            if next.and_then(|i| self.playlist.entries.get(i)).is_some_and(|e| e.live) {
                self.go(true, true, false);
            }
        }
        // (A station at an address like a file's has no length either.)
        if state == PlayState::Playing && (self.main.duration.is_none() || self.playlist.current().is_some_and(|e| e.live)) {
            let now = gamp_core::sources::icy::title();
            if now.is_some() && now != self.station {
                self.station = now;
                self.update_title();
            }
        }
        if state == PlayState::Playing {
            self.reopened = false;
        }
        // While a seek is on its way (slow, far into a long stream), the time
        // and the position bar show where it's going, and that's the place.
        if self.main.pressed != Some(Control::Position) {
            let target = self.seek_wait.map(|w| w.0).or(self.resume.as_ref().map(|r| r.3));
            let to = match (target, self.main.duration) {
                (Some(to), Some(d)) if d > 0.0 => Some(((to - start) / d) as f32),
                _ => None,
            };
            if to != self.main.seeking {
                self.main.seeking = to;
                self.mark(Kind::Main);
            }
        }
        // The place Gamp reopened at, reached: from now on, what plays is the place.
        // Or it never got there (a stream that can't seek) and it plays anyway.
        if let Some(r) = &self.resume {
            let there = s.track.is_some() && (s.position - r.3).abs() < 2.0;
            if there || state == PlayState::Playing && self.seek_wait.is_none() {
                log::info!("resume: {} ({:.1}s)", if there { "there" } else { "gave up, playing" }, s.position);
                self.resume = None;
            }
        }
        let current = self.heard_part(&s).is_some_and(|(i, _)| i == self.playlist.current);
        if state != PlayState::Stopped && current && self.resume.is_none() {
            if let Some(e) = self.playlist.current() {
                self.heard = Some((self.playlist.current, e.path.clone(), e.url.clone(), self.seek_wait.map_or(s.position, |w| w.0)));
            }
        }
        if let Some(f) = s.format {
            self.main.duration = self.part_length(f.duration);
        }
    }

    /// Parts and places: a part that ends where the next row isn't its
    /// file's next part moves on by itself; long things keep their place;
    /// what plays is told to scrobbling and Discord.
    fn long_tick(&mut self, s: &gamp_audio::Status) {
        let Some(e) = self.playlist.current().cloned() else { return };
        // (Until the engine is at the row just picked, its place is another song's.)
        let current = self.heard_part(s).is_some_and(|(i, _)| i == self.playlist.current);
        let playing = s.state == State::Playing && current && self.seek_wait.is_none();
        if playing && e.end.is_some_and(|end| s.position >= end) {
            let runs_on = self.playlist.after(self.playlist.current).and_then(|n| self.playlist.entries.get(n)).is_some_and(|n| e.runs_into(n));
            if !runs_on {
                if std::mem::take(&mut self.stop_after) || !self.go(true, true, false) {
                    self.stop();
                }
                return;
            }
        }
        if playing && self.place_saved.elapsed() >= Duration::from_secs(10) {
            self.place_saved = Instant::now();
            if crate::longform::keeps_place(&e, s.format.as_ref().and_then(|f| f.duration)) {
                match s.format.as_ref().and_then(|f| f.duration) {
                    Some(d) if d - s.position < 30.0 => self.places.finished(&e.file_key()),
                    _ => self.places.remember(&e.file_key(), s.position),
                }
                self.places.save();
            }
        }
        let elapsed = self.main.elapsed;
        self.social.tick(&e, elapsed, self.main.duration, playing);
    }

    /// The current row's length: a part's, else the file's.
    fn part_length(&self, file: Option<f64>) -> Option<f64> {
        match self.playlist.current() {
            Some(e) if e.start > 0.0 || e.end.is_some() => e.end.or(file).map(|end| end - e.start),
            _ => file,
        }
    }

    pub(crate) fn toggle_stop_after(&mut self) {
        self.stop_after = !self.stop_after;
        if self.stop_after {
            self.player.unqueue();
            self.say("STOP AFTER THIS TRACK: ON");
        } else {
            self.line_up();
            self.say("STOP AFTER THIS TRACK: OFF");
        }
    }

    /// Starts (minutes > 0) or cancels the sleep timer.
    pub(crate) fn set_sleep(&mut self, minutes: u64) {
        self.player.set_volume(self.main.volume);
        self.sleep_at = (minutes > 0).then(|| (Instant::now() + Duration::from_secs(minutes * 60), SLEEP_FADE));
        if minutes > 0 { self.say_f("SLEEP TIMER: {} MINUTES", &[&minutes]) } else { self.say("SLEEP TIMER: OFF") }
    }

    /// Shift+V, as in Winamp: fade out over a few seconds, then stop.
    pub(crate) fn fade_stop(&mut self) {
        if self.main.state == PlayState::Playing {
            self.sleep_at = Some((Instant::now() + Duration::from_secs(3), 3.0));
        } else {
            self.player.stop();
        }
    }

    /// The sleep timer: the last `fade` seconds fade out, then it stops.
    fn sleep_tick(&mut self) {
        let Some((at, fade)) = self.sleep_at else { return };
        let left = at.saturating_duration_since(Instant::now()).as_secs_f32();
        if left > 0.0 {
            if left < fade {
                self.player.set_volume(self.main.volume * left / fade);
            }
            return;
        }
        self.sleep_at = None;
        self.player.stop();
        self.player.set_volume(self.main.volume);
        if fade == SLEEP_FADE {
            self.say("SLEEP TIMER: GOOD NIGHT");
        }
    }

    /// Animation and housekeeping, about 30 times a second while busy.
    /// Does `work` on a thread of its own and hands its answer to `done`: a
    /// drive that sleeps or is gone must not hold up the windows.
    pub(crate) fn beside<R: Send + 'static>(&mut self, wait: Duration, work: impl FnOnce() -> R + Send + 'static, done: impl FnOnce(&mut App, R) + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            crate::backend::wake();
        });
        match rx.recv_timeout(wait) {
            Ok(r) => done(self, r),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {}
            Err(_) => {
                let mut done = Some(done);
                self.jobs.push(Box::new(move |app| match rx.try_recv() {
                    Ok(r) => {
                        if let Some(done) = done.take() {
                            done(app, r);
                        }
                        true
                    }
                    Err(e) => e == std::sync::mpsc::TryRecvError::Disconnected,
                }));
            }
        }
    }

    /// `beside`, with the usual moment to be done on the spot.
    pub(crate) fn soon<R: Send + 'static>(&mut self, work: impl FnOnce() -> R + Send + 'static, done: impl FnOnce(&mut App, R) + 'static) {
        self.beside(GRACE, work, done);
    }

    pub(crate) fn jobs_tick(&mut self) {
        let mut jobs = std::mem::take(&mut self.jobs);
        jobs.retain_mut(|j| !j(self));
        jobs.append(&mut self.jobs); // begun meanwhile
        self.jobs = jobs;
    }

    pub fn tick(&mut self) {
        self.jobs_tick();
        self.focus_tick();
        self.keep_docked();
        self.poll_audio();
        self.sleep_tick();
        self.seek_tick();
        let silent = self.player.no_device() && self.main.state == PlayState::Playing;
        if silent && self.main.message.is_none() {
            self.main.message = Some(tm(NO_DEVICE).into());
            self.mark(Kind::Main);
        } else if !silent && self.main.message.as_deref() == Some(tm(NO_DEVICE)) {
            self.main.message = None;
            self.mark(Kind::Main);
        }
        self.open_poll();
        self.update_poll();
        self.update_tick();
        if self.message_until.is_some_and(|t| Instant::now() >= t) {
            self.message_until = None;
            if self.main.pressed.is_none() {
                self.main.message = None;
                self.mark(Kind::Main);
            }
        }
        self.drop_tick_name();
        self.media_tick();
        self.social_poll();
        self.lib_poll();
        if self.pending_scan.is_some_and(|t| Instant::now() >= t) {
            self.pending_scan = None;
            if let Some(b) = &self.backend {
                b.scan_status();
            }
        }
        if self.pending_refresh.is_some_and(|t| Instant::now() >= t) {
            self.pending_refresh = None;
            if let Some(b) = &self.backend {
                b.refresh_sources();
                b.config();
            }
        }
        let now = Instant::now();
        if self.main.state == PlayState::Playing && self.main.vis_mode != VisMode::Off {
            self.player.waveform(&mut self.wave);
            match self.main.vis_mode {
                VisMode::Analyzer => {
                    self.spectrum.compute(&self.wave, &mut self.spec);
                    analysis::bars(&self.spec, self.player.output_rate(), 19, &mut self.bars);
                    self.main.analyzer.update(&self.bars);
                }
                _ => {
                    self.main.wave.clear();
                    self.main.wave.extend_from_slice(&self.wave[self.wave.len() - 256..]);
                }
            }
            self.mark(Kind::Main);
        } else if self.main.analyzer.peaks.iter().any(|p| *p > 0.0) {
            self.main.analyzer.decay();
            self.mark(Kind::Main);
        }
        // A message scrolls from its start; the title picks up where it was.
        let shown = self.main.message.as_ref().unwrap_or(&self.main.title);
        if *shown != self.shown {
            let was_title = self.shown == self.main.title;
            self.shown = shown.clone();
            if self.main.message.is_some() {
                if was_title {
                    self.title_scroll = Some(self.main.scroll);
                }
                self.main.scroll = 0;
            } else if let Some(s) = self.title_scroll.take() {
                self.main.scroll = s;
            }
            self.mark(Kind::Main);
        }
        if now.duration_since(self.marquee_at) >= MARQUEE_STEP {
            self.marquee_at = now;
            if self.shown.chars().count() * 5 > 154 {
                self.main.scroll += 5;
                self.mark(Kind::Main);
            }
            if self.wins.get(&Kind::Library).is_some_and(|w| w.visible) {
                self.lib_dots();
            }
            // Still connecting: the dots go round, so it's plainly working.
            let connecting = tm(CONNECTING);
            if let Some(m) = self.main.message.as_mut().filter(|m| m.starts_with(connecting)) {
                let dots = (m.len() - connecting.len() + 1) % 4;
                *m = format!("{connecting}{}", ".".repeat(dots));
            }
        }
        if now.duration_since(self.blink_at) >= Duration::from_millis(1000) {
            self.blink_at = now;
            // Reopened where it was: the time stays up, plain to see, until it plays.
            self.main.blink_on = self.reopened || !self.main.blink_on;
            if self.main.state == PlayState::Paused {
                self.mark(Kind::Main);
            }
        }
    }

    pub fn busy(&self) -> bool {
        // An update on its way, or a stream being connected: nobody has to touch Gamp for it to go on.
        !self.opening.is_empty() || !self.jobs.is_empty() || self.message_until.is_some() || self.update_coming || self.main.message.as_ref().is_some_and(|m| m.starts_with(tm(CONNECTING))) || self.save_due.is_some() || self.save_failed.is_some() || self.stirred.elapsed() < Duration::from_secs(10) || self.pending_refresh.is_some() || self.pending_scan.is_some() || self.main.state != PlayState::Stopped || self.main.analyzer.peaks.iter().any(|p| *p > 0.0) || self.main.message.as_ref().unwrap_or(&self.main.title).chars().count() * 5 > 154 || self.drag.is_some()
    }

    // ---- pointer --------------------------------------------------------

    pub fn find_pointer(&mut self, k: Kind) {
        if let Some(w) = self.win_mut(k) {
            w.find_pointer();
        }
    }

    pub fn cursor_moved(&mut self, k: Kind, x: f64, y: f64, el: Option<&ActiveEventLoop>) {
        if let Some(w) = self.win_mut(k) {
            w.set_cursor(x, y);
        }
        if self.drag.as_ref().is_some_and(|d| d.kind == k) {
            return self.drag_windows();
        }
        if self.resize.is_some() && k == Kind::Playlist {
            return self.resize_playlist();
        }
        if self.resize.is_some() && k == Kind::Library {
            return self.resize_library();
        }
        if self.resize.is_some() && k == Kind::Vis {
            return self.drop_resize();
        }
        let (cx, cy) = self.win(k).map(|w| w.cursor).unwrap_or((0, 0));
        match k {
            Kind::Main if self.main.pressed.is_some() => self.main_drag(cx),
            Kind::Eq if self.eq.pressed.is_some() => self.eq_drag(cx, cy),
            Kind::Playlist => self.pl_move(cx, cy),
            Kind::Library => self.lib_drag(cx, cy),
            Kind::Menu(i) if !self.menu_rests(i) => self.menu_hover(i, cx, cy, el),
            _ => {}
        }
    }

    pub(crate) fn double_click(&mut self, k: Kind, x: i32, y: i32) -> bool {
        let dbl = self.last_click.is_some_and(|(t, lk, lx, ly)| lk == k && t.elapsed() < DOUBLE_CLICK && (lx - x).abs() < 4 && (ly - y).abs() < 4);
        self.last_click = Some((Instant::now(), k, x, y));
        dbl
    }

    /// Every window that docks and snaps to the others.
    pub(crate) const DOCKABLE: [Kind; 7] = [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis, Kind::Jump, Kind::Info];

    /// Starts moving a window (and, for the main window, everything docked
    /// to it).
    pub(crate) fn start_drag(&mut self, k: Kind) {
        let Some(start) = self.win(k).map(Win::global_cursor) else { return };
        let kinds = Self::DOCKABLE;
        let mut group = vec![(k, self.win(k).map(|w| w.pos).unwrap_or_default())];
        if k == Kind::Main {
            let visible: Vec<Kind> = kinds.iter().copied().filter(|k| self.rect(*k).is_some()).collect();
            let rects: Vec<Rect> = visible.iter().filter_map(|k| self.rect(*k)).collect();
            if let Some(me) = visible.iter().position(|v| *v == Kind::Main) {
                group = layout::docked_group(&rects, me).into_iter().map(|i| (visible[i], (rects[i].x, rects[i].y))).collect();
            }
        }
        self.drag = Some(Drag { kind: k, start, group });
    }

    fn drag_windows(&mut self) {
        let Some(d) = &self.drag else { return };
        let Some(now) = self.win(d.kind).map(Win::global_cursor) else { return };
        let (dx, dy) = ((now.0 - d.start.0).round() as i32, (now.1 - d.start.1).round() as i32);
        let group = d.group.clone();
        // Snap the moved group to the other windows and the screen.
        let moving: Vec<Rect> = group
            .iter()
            .filter_map(|(k, (x, y))| self.rect(*k).map(|r| Rect { x: x + dx, y: y + dy, ..r }))
            .collect();
        let others: Vec<Rect> = Self::DOCKABLE.iter().filter(|k| !group.iter().any(|(g, _)| g == *k)).filter_map(|k| self.rect(*k)).collect();
        let screen = self.screen();
        let scale = self.win(d.kind).map(Win::scale).unwrap_or(1.0);
        let (sx, mut sy) = layout::snap(&moving, &others, screen, (10.0 * scale) as i32);
        // macOS keeps each window below the menu bar on its own, which would
        // push the main window down over the ones docked under it: the
        // whole group stops there instead (unless a screen above takes it).
        if cfg!(target_os = "macos") {
            sy += layout::below_top(&moving.iter().map(|r| Rect { x: r.x + sx, y: r.y + sy, ..*r }).collect::<Vec<_>>(), &self.screens());
        }
        for (k, (x, y)) in group {
            if let Some(w) = self.wins.get_mut(&k) {
                w.move_to(x + dx + sx, y + dy + sy);
            }
        }
    }

    pub fn press(&mut self, k: Kind, el: Option<&ActiveEventLoop>) {
        // A click anywhere else closes an open menu.
        if !matches!(k, Kind::Menu(_)) && !self.menus.is_empty() {
            self.close_menus();
            return;
        }
        let (x, y) = self.win(k).map(|w| w.cursor).unwrap_or((0, 0));
        match k {
            Kind::Main => self.main_press(x, y, el),
            Kind::Eq => self.eq_press(x, y, el),
            Kind::Playlist => self.pl_press(x, y),
            Kind::Library => self.lib_press(x, y),
            Kind::Vis => self.drop_press(x, y),
            Kind::Jump => self.jump_press(x, y),
            Kind::Info => self.info_press(x, y),
            Kind::Menu(_) => {}
        }
    }

    pub fn release(&mut self, k: Kind, el: Option<&ActiveEventLoop>) {
        if self.drag.take().is_some() {
            return;
        }
        if let Some(r) = self.resize.take() {
            // Back to keeping the top-left corner (a left or top edge drag of
            // G-Drop kept the opposite one).
            if r.dir.0 < 0 || r.dir.1 < 0 {
                if let Some(w) = self.win(k) {
                    w.keep_picture((0, 0));
                }
            }
            return;
        }
        match k {
            Kind::Main => self.main_release(el),
            Kind::Eq => self.eq_release(el),
            Kind::Playlist => self.pl_release(el),
            Kind::Library => self.lib_release(),
            Kind::Vis => self.drop_release(),
            Kind::Jump => self.jump_release(),
            Kind::Info => self.info_release(),
            Kind::Menu(i) => self.menu_release(i, el),
        }
    }

    /// Right-click: Winamp's main menu, wherever you are.
    pub fn context_menu(&mut self, k: Kind, el: Option<&ActiveEventLoop>) {
        let at = self.win(k).map(Win::global_cursor).unwrap_or_default();
        let items = match k {
            Kind::Library => self.lib_row_menu(),
            Kind::Playlist => self.pl_row_menu(),
            Kind::Vis => Some(self.drop_menu()),
            _ => None,
        }
        .unwrap_or_else(|| self.main_menu());
        self.open_menu(items, (at.0 as i32, at.1 as i32), el);
    }

    // ---- main window ------------------------------------------------------

    fn main_press(&mut self, x: i32, y: i32, el: Option<&ActiveEventLoop>) {
        let Some(c) = main_window::hit_view(x, y, &self.main) else { return };
        if c == Control::TitleBar {
            if self.double_click(Kind::Main, x, y) {
                self.toggle_shade(Kind::Main);
            } else {
                self.start_drag(Kind::Main);
            }
            return;
        }
        if c == Control::Options {
            let at = self.win(Kind::Main).map(|w| (w.pos.0 + (6.0 * w.scale() * self.size) as i32, w.pos.1 + (14.0 * w.scale() * self.size) as i32)).unwrap_or_default();
            let items = self.main_menu();
            self.open_menu(items, at, el);
            return;
        }
        self.main.pressed = Some(c);
        self.main_drag(x);
        self.mark(Kind::Main);
    }

    fn main_drag(&mut self, x: i32) {
        match self.main.pressed {
            Some(Control::Volume) => self.set_volume(main_window::volume_at(x), true),
            Some(Control::Balance) => self.set_balance(main_window::balance_at(x), true),
            Some(Control::Position) if self.main.duration.is_some() => {
                let p = main_window::position_at(x, self.main.shade);
                self.main.seeking = Some(p);
                let d = self.main.duration.unwrap_or(0.0);
                self.main.message = Some(tmf("SEEK TO: {}/{} ({}%)", &[&clock(d * p as f64), &clock(d), &(p * 100.0).round()]));
                self.mark(Kind::Main);
            }
            _ => {}
        }
    }

    fn main_release(&mut self, el: Option<&ActiveEventLoop>) {
        let Some(c) = self.main.pressed.take() else { return };
        let (x, y) = self.win(Kind::Main).map(|w| w.cursor).unwrap_or((0, 0));
        let over = main_window::hit_view(x, y, &self.main) == Some(c);
        self.main.message = None;
        self.mark(Kind::Main);
        match c {
            Control::Position => {
                // The bar stays where it was let go until the seek lands.
                if let (Some(p), Some(d)) = (self.main.seeking, self.main.duration) {
                    self.seek(d * p as f64);
                }
            }
            Control::Volume | Control::Balance => {}
            _ if !over => {}
            Control::Previous => self.step(false),
            Control::Next => self.step(true),
            Control::Play => self.play(),
            Control::Pause => self.pause(),
            Control::Stop => self.stop(),
            Control::Eject => self.pick_files(true),
            Control::Shuffle => self.set_shuffle(!self.main.shuffle),
            Control::Repeat => self.set_repeat(!self.main.repeat),
            Control::Equalizer => self.toggle_window(Kind::Eq),
            Control::Playlist => self.toggle_window(Kind::Playlist),
            Control::Time => self.main.show_remaining = !self.main.show_remaining,
            Control::Vis => {
                self.main.vis_mode = match self.main.vis_mode {
                    VisMode::Analyzer => VisMode::Oscilloscope,
                    VisMode::Oscilloscope => VisMode::Off,
                    VisMode::Off => VisMode::Analyzer,
                }
            }
            Control::Close => self.close(),
            Control::Update => self.update_install(),
            Control::Minimize => {
                for w in self.wins.values().filter(|w| w.visible) {
                    if let Some(w) = &w.window {
                        w.set_minimized(true);
                    }
                }
                self.minimized = Some(Instant::now());
            }
            Control::Shade => self.toggle_shade(Kind::Main),
            Control::Clutter('d') => self.toggle_double(),
            Control::Clutter('i') => self.info_show_selected(),
            Control::Clutter('a') => self.toggle_on_top(),
            Control::Clutter('o') => {
                let at = self.win(Kind::Main).map(Win::global_cursor).unwrap_or_default();
                let items = self.main_menu();
                self.open_menu(items, (at.0 as i32, at.1 as i32), el);
            }
            Control::Clutter('v') => {
                let at = self.win(Kind::Main).map(Win::global_cursor).unwrap_or_default();
                let items = self.vis_menu();
                self.open_menu(items, (at.0 as i32, at.1 as i32), el);
            }
            _ => {}
        }
    }

    // ---- equalizer --------------------------------------------------------

    fn eq_press(&mut self, x: i32, y: i32, el: Option<&ActiveEventLoop>) {
        let Some(c) = eq_window::hit(x, y, self.eq.shade) else { return };
        if c == eq_window::Control::TitleBar {
            if self.double_click(Kind::Eq, x, y) {
                self.toggle_shade(Kind::Eq);
            } else {
                self.start_drag(Kind::Eq);
            }
            return;
        }
        if c == eq_window::Control::Presets {
            let at = self.win(Kind::Eq).map(|w| (w.pos.0 + (217.0 * w.scale() * self.size) as i32, w.pos.1 + (30.0 * w.scale() * self.size) as i32)).unwrap_or_default();
            let items = self.preset_menu();
            self.open_menu(items, at, el);
            return;
        }
        self.eq.pressed = Some(c);
        self.eq_drag(x, y);
        self.mark(Kind::Eq);
    }

    fn eq_drag(&mut self, x: i32, y: i32) {
        match self.eq.pressed {
            Some(eq_window::Control::Preamp) => {
                self.eq.preamp = eq_window::db_at(y);
                self.apply_eq();
            }
            Some(eq_window::Control::Band(i)) => {
                self.eq.bands[i] = eq_window::db_at(y);
                self.apply_eq();
            }
            Some(eq_window::Control::Volume) => self.set_volume(((x - 61) as f32 / 94.0).clamp(0.0, 1.0), false),
            Some(eq_window::Control::Balance) => self.set_balance((((x - 164) as f32 / 40.0).clamp(0.0, 1.0)) * 2.0 - 1.0, false),
            _ => {}
        }
    }

    fn eq_release(&mut self, _el: Option<&ActiveEventLoop>) {
        let Some(c) = self.eq.pressed.take() else { return };
        let (x, y) = self.win(Kind::Eq).map(|w| w.cursor).unwrap_or((0, 0));
        let over = eq_window::hit(x, y, self.eq.shade) == Some(c);
        self.mark(Kind::Eq);
        if !over {
            return;
        }
        match c {
            eq_window::Control::On => {
                self.eq.on = !self.eq.on;
                self.apply_eq();
            }
            eq_window::Control::Auto => self.say("NO AUTOMATIC PRESETS IN GAMP"),
            eq_window::Control::Close => self.toggle_window(Kind::Eq),
            eq_window::Control::Shade => self.toggle_shade(Kind::Eq),
            _ => {}
        }
    }

    // ---- playlist ---------------------------------------------------------

    fn pl_press(&mut self, x: i32, y: i32) {
        let Some(c) = plw::hit(&self.pl, x, y) else { return };
        match c {
            plw::Control::TitleBar => {
                if self.double_click(Kind::Playlist, x, y) {
                    self.toggle_shade(Kind::Playlist);
                } else {
                    self.start_drag(Kind::Playlist);
                }
                return;
            }
            plw::Control::Resize => {
                if let Some(w) = self.win(Kind::Playlist) {
                    self.resize = Some(Resize { start: w.global_cursor(), size: self.pl.size(), ..Default::default() });
                }
                return;
            }
            plw::Control::Track(i) => {
                let dbl = self.double_click(Kind::Playlist, x, y);
                if dbl {
                    self.play_index(i);
                } else if self.modifiers.shift_key() {
                    let last = self.pl_anchor.filter(|a| *a < self.playlist.entries.len());
                    let anchor = last.or(self.pl.selected.iter().next().copied()).unwrap_or(i);
                    self.pl_anchor = Some(anchor);
                    let (a, b) = (anchor.min(i), anchor.max(i));
                    self.pl.selected = (a..=b).collect();
                } else if self.modifiers.control_key() || self.modifiers.super_key() {
                    if !self.pl.selected.remove(&i) {
                        self.pl.selected.insert(i);
                    }
                    self.pl_anchor = Some(i);
                } else {
                    if !self.pl.selected.contains(&i) {
                        self.pl.selected = BTreeSet::from([i]);
                    } else if self.pl.selected.len() > 1 {
                        self.pl_pick = Some(i); // (all of them may be about to be dragged)
                    }
                    self.pl_anchor = Some(i);
                    self.pl_drag = Some(i);
                }
                self.sync_playlist();
            }
            plw::Control::Empty => {
                self.pl.selected.clear();
                self.sync_playlist();
            }
            plw::Control::Scroll => {
                self.pl.top = plw::scroll_top_at(&self.pl, y);
            }
            plw::Control::Menu(m) => {
                if self.pl.menu.is_none() {
                    // The bottom item sits over the button, so a plain
                    // click on ADD is "add files" (REM: remove selected,
                    // SEL: all, MISC: misc opts, LIST: open), like Winamp.
                    let h = self.pl.size().1 as i32;
                    self.pl.menu = Some((m, plw::menu_item(m, h, y)));
                }
            }
            _ => {}
        }
        self.pl.pressed = Some(c);
        self.mark(Kind::Playlist);
    }

    fn pl_move(&mut self, x: i32, y: i32) {
        let h = self.pl.size().1 as i32;
        if let Some((m, _)) = self.pl.menu {
            let hover = plw::menu_item(m, h, y).filter(|_| x >= m.x(self.pl.size().0 as i32) && x < m.x(self.pl.size().0 as i32) + 22);
            if self.pl.menu != Some((m, hover)) {
                self.pl.menu = Some((m, hover));
                self.mark(Kind::Playlist);
            }
            return;
        }
        match self.pl.pressed {
            Some(plw::Control::Scroll) => {
                self.pl.top = plw::scroll_top_at(&self.pl, y);
                self.mark(Kind::Playlist);
            }
            // Dragging selected tracks moves them.
            Some(plw::Control::Track(_)) => {
                let Some(from) = self.pl_drag else { return };
                let to = (((y - 23) / plw::ROW).max(0) as usize + self.pl.top).min(self.playlist.entries.len().saturating_sub(1));
                if to != from {
                    self.move_selection(to as isize - from as isize);
                    self.pl_drag = Some(to);
                    self.pl_pick = None;
                }
            }
            _ => {}
        }
    }

    /// Moves the selected tracks by `delta` rows, keeping them together.
    fn move_selection(&mut self, delta: isize) {
        let n = self.playlist.entries.len() as isize;
        let sel: Vec<usize> = self.pl.selected.iter().copied().collect();
        if sel.is_empty() || delta == 0 {
            return;
        }
        let lo = *sel.first().unwrap() as isize;
        let hi = *sel.last().unwrap() as isize;
        let delta = delta.clamp(-lo, n - 1 - hi);
        if delta == 0 {
            return;
        }
        let mut order: Vec<usize> = (0..n as usize).filter(|i| !self.pl.selected.contains(i)).collect();
        let insert_at = (lo + delta) as usize;
        let insert_at = insert_at.min(order.len());
        for (k, i) in sel.iter().enumerate() {
            order.insert(insert_at + k, *i);
        }
        let entries = std::mem::take(&mut self.playlist.entries);
        self.playlist.entries = order.iter().map(|i| entries[*i].clone()).collect();
        self.pl.selected = (insert_at..insert_at + sel.len()).collect();
        // (By its row: the same song can be there twice.)
        self.playlist.current = order.iter().position(|i| *i == self.playlist.current).unwrap_or(0);
        self.playlist.reshuffle();
        self.reordered();
    }

    fn pl_release(&mut self, el: Option<&ActiveEventLoop>) {
        self.pl_drag = None;
        if let Some(i) = self.pl_pick.take() {
            self.pl.selected = BTreeSet::from([i]);
            self.sync_playlist();
        }
        let pressed = self.pl.pressed.take();
        self.mark(Kind::Playlist);
        if let Some((m, hover)) = self.pl.menu.take() {
            if let Some(i) = hover {
                self.pl_menu_action(m, i, el);
            }
            return;
        }
        let (x, y) = self.win(Kind::Playlist).map(|w| w.cursor).unwrap_or((0, 0));
        let over = plw::hit(&self.pl, x, y);
        match pressed {
            Some(plw::Control::Close) if over == pressed => self.toggle_window(Kind::Playlist),
            Some(plw::Control::Shade) if over == pressed => self.toggle_shade(Kind::Playlist),
            Some(plw::Control::Mini(m)) if over == pressed => match m {
                Mini::Previous => self.step(false),
                Mini::Play => self.play(),
                Mini::Pause => self.pause(),
                Mini::Stop => self.stop(),
                Mini::Next => self.step(true),
                Mini::Eject => self.pick_files(true),
            },
            _ => {}
        }
    }

    fn pl_menu_action(&mut self, m: PlMenu, i: usize, _el: Option<&ActiveEventLoop>) {
        let n = self.playlist.entries.len();
        match (m, i) {
            (PlMenu::Add, 0) => {
                // Winamp's "Add URL": the library's radio search takes any address.
                if !self.wins.get(&Kind::Library).is_some_and(|w| w.visible) {
                    self.toggle_window(Kind::Library);
                }
                self.lib_open(crate::library::Page::Search { sid: "radio".into(), title: "Internet Radio › Search".into() }, true);
            }
            (PlMenu::Add, 1) => self.pick_folder(false),
            (PlMenu::Add, 2) => self.pick_files(false),
            (PlMenu::Remove, 1) => self.clear_playlist(),
            // (Nothing picked: nothing to crop to. It used to take every row away.)
            (PlMenu::Remove, 2) if self.pl.selected.is_empty() => {}
            (PlMenu::Remove, 2) => self.keep_only(self.pl.selected.clone()),
            (PlMenu::Remove, 3) => self.remove_selected(),
            (PlMenu::Remove, 0) => {
                // Remove files that are gone.
                let mut files: Vec<PathBuf> = self.playlist.entries.iter().filter(|e| e.url.is_none()).map(|e| e.path.clone()).collect();
                files.sort();
                files.dedup();
                let work = move || -> std::collections::HashSet<PathBuf> { files.into_iter().filter(|p| !p.exists()).collect() };
                self.soon(work, |app, gone| {
                    let keep = app.playlist.entries.iter().enumerate().filter(|(_, e)| e.url.is_some() || !gone.contains(&e.path)).map(|(i, _)| i).collect();
                    app.keep_only(keep);
                });
            }
            (PlMenu::Select, 0) => self.pl.selected = (0..n).filter(|i| !self.pl.selected.contains(i)).collect(),
            (PlMenu::Select, 1) => self.pl.selected.clear(),
            (PlMenu::Select, 2) => self.pl.selected = (0..n).collect(),
            (PlMenu::Misc, 1) => self.info_show_selected(),
            (PlMenu::Misc, 2) => {
                // Winamp's "Misc. opts" submenu.
                let at = self.win(Kind::Playlist).map(Win::global_cursor).unwrap_or_default();
                let items = vec![
                    Item::action("misc:html", "Generate HTML playlist"),
                    Item::action("misc:reread", "Read extended info on selected files"),
                ];
                self.open_menu(items, (at.0 as i32, at.1 as i32), _el);
            }
            (PlMenu::Misc, 0) => {
                // Winamp's sort choices, as a pop-up at the pointer.
                let at = self.win(Kind::Playlist).map(Win::global_cursor).unwrap_or_default();
                let items = playlist::Sort::ALL.iter().map(|s| Item::action(s.id(), s.label())).collect();
                self.open_menu(items, (at.0 as i32, at.1 as i32), _el);
            }
            (PlMenu::List, 0) => self.clear_playlist(),
            (PlMenu::List, 1) => self.save_playlist(),
            (PlMenu::List, 2) => {
                // Saved playlists by name, as a pop-up at the pointer.
                let at = self.win(Kind::Playlist).map(Win::global_cursor).unwrap_or_default();
                let mut items: Vec<Item> = self.saved_playlists().into_iter().map(|p| Item::action(format!("list:{}", p.display()), p.file_stem().unwrap_or_default().to_string_lossy())).collect();
                if !items.is_empty() {
                    items.push(Item::Separator);
                }
                items.push(Item::action("list:file", "From file…"));
                self.open_menu(items, (at.0 as i32, at.1 as i32), _el);
            }
            _ => {}
        }
        self.sync_playlist();
    }

    /// Right-click on a track: select it (unless it's in the selection),
    /// then Add to Favorites / Remove above the main menu.
    fn pl_row_menu(&mut self) -> Option<Vec<Item>> {
        let (x, y) = self.win(Kind::Playlist)?.cursor;
        let Some(plw::Control::Track(i)) = plw::hit(&self.pl, x, y) else { return None };
        Some(self.pl_menu_for(i))
    }

    pub(crate) fn pl_menu_for(&mut self, i: usize) -> Vec<Item> {
        if !self.pl.selected.contains(&i) {
            self.pl.selected = BTreeSet::from([i]);
            self.mark(Kind::Playlist);
        }
        let mut items = vec![Item::action("pl:fav", "Add to Favorites"), Item::action("pl:remove", "Remove"), Item::Separator];
        items.extend(self.main_menu());
        items
    }

    /// These playlist rows into Favorites, playing from where they play now.
    fn favorite(&mut self, rows: &BTreeSet<usize>) {
        let items: Vec<gamp_core::sources::Item> = (rows.iter())
            .filter_map(|&i| self.playlist.entries.get(i))
            .map(|e| {
                // A loose file, or a part of one, keeps its path; favorite_entry reads it back.
                let id = match &e.url {
                    Some(u) => format!("playlist\u{1f}{u}"),
                    None if e.start > 0.0 || e.end.is_some() => format!("part\u{1f}{}\u{1f}{}\u{1f}{}", e.start, e.end.map(|x| x.to_string()).unwrap_or_default(), e.path.display()),
                    None => format!("file\u{1f}{}", e.path.display()),
                };
                gamp_core::sources::Item { url: e.url.clone(), live: e.live, duration: e.duration, ..gamp_core::sources::Item::track(id, &e.title).by(&e.artist) }
            })
            .collect();
        if let (Some(b), false) = (&self.backend, items.is_empty()) {
            b.action("playlist".into(), "fav:add".into(), items);
        }
    }

    /// A loose file (or a CUE track, a chapter) that was favorited from the playlist.
    pub(crate) fn favorite_entry(i: &gamp_core::sources::Item) -> Option<Entry> {
        if let Some(path) = i.id.strip_prefix("file\u{1f}") {
            return Some(Entry::read(std::path::Path::new(path)));
        }
        let mut p = i.id.strip_prefix("part\u{1f}")?.splitn(3, '\u{1f}');
        let (start, end, path) = (p.next()?.parse().ok()?, p.next()?.parse().ok(), p.next()?);
        let e = Self::listed_entry(playlist::Listed::Part { path: path.into(), start, end, title: String::new() });
        // The part's own name, not the whole file's.
        Some(Entry { title: i.title.clone(), artist: i.artist.clone(), ..e })
    }

    pub(crate) fn keep_for_undo(&mut self) {
        if !self.playlist.entries.is_empty() {
            self.undo.push((self.playlist.entries.clone(), self.playlist.current));
            // ponytail: ten steps, each a whole copy of the list.
            if self.undo.len() > 10 {
                self.undo.remove(0);
            }
        }
    }

    /// ⌘Z, Ctrl+Z: the playlist as it was before the last change. What plays goes on.
    pub(crate) fn undo_playlist(&mut self) {
        let Some((entries, current)) = self.undo.pop() else { return };
        self.opening.clear();
        let playing = self.playlist.current().filter(|_| self.main.state != PlayState::Stopped).map(|e| e.key());
        // (A song can be in the list twice: the row it had, if it is there.)
        let found = playing.and_then(|k| Some(current).filter(|i| entries.get(*i).is_some_and(|e| e.key() == k)).or_else(|| entries.iter().position(|e| e.key() == k)));
        self.playlist.set(entries);
        self.playlist.current = found.unwrap_or(current).min(self.playlist.entries.len() - 1);
        self.playlist.reshuffle();
        self.pl.selected.clear();
        if found.is_some() {
            self.reordered();
        } else {
            self.relink(false, Some(self.playlist.current));
        }
        self.pl.reveal(self.playlist.current);
        self.say("PLAYLIST IS BACK");
    }

    /// After the list was emptied: how to get it back.
    fn say_undo(&mut self) {
        if !self.undo.is_empty() {
            self.say_f("{} BRINGS THE LIST BACK", &[&if cfg!(target_os = "macos") { "CMD+Z" } else { "CTRL+Z" }]);
        }
    }

    fn clear_playlist(&mut self) {
        self.keep_for_undo();
        self.opening.clear();
        self.player.stop();
        self.playlist.set(Vec::new());
        self.ids.clear();
        self.pl.selected.clear();
        self.update_title();
        self.say_undo();
    }

    fn keep_only(&mut self, keep: BTreeSet<usize>) {
        if keep.len() == self.playlist.entries.len() {
            return;
        }
        self.keep_for_undo();
        let was = self.playlist.current;
        // The playing row, or if it was removed, the one that came after it
        // (the removed track plays to its end, then that one).
        let left = self.playlist.keep(&keep);
        self.pl.selected.clear();
        if keep.contains(&was) {
            self.reordered();
        } else {
            self.relink(false, (left || self.playlist.repeat).then_some(self.playlist.current));
        }
    }

    fn remove_selected(&mut self) {
        let keep: BTreeSet<usize> = (0..self.playlist.entries.len()).filter(|i| !self.pl.selected.contains(i)).collect();
        self.keep_only(keep);
    }

    /// MISC › Misc opts › Generate HTML playlist: writes the page to the
    /// data folder and shows it in the browser.
    fn html_playlist(&mut self) {
        let page = playlist::html(&self.playlist.entries);
        let path = gamp_core::store::data_dir().join("playlist.html");
        match std::fs::write(&path, page) {
            Ok(()) => {
                self.say_f("HTML PLAYLIST: {} TRACKS", &[&self.playlist.entries.len()]);
                if !cfg!(test) {
                    crate::backend::open_in_browser(&crate::media::file_url(&path));
                }
            }
            Err(e) => self.say_f("COULDN'T WRITE {}: {}", &[&path.display(), &e]),
        }
    }

    /// MISC › Misc opts › Read extended info: re-reads tags and length for
    /// the selected files (all files when nothing is selected).
    fn reread_selected(&mut self) {
        let which: Vec<usize> = if self.pl.selected.is_empty() { (0..self.playlist.entries.len()).collect() } else { self.pl.selected.iter().copied().collect() };
        // A CUE track or a chapter has its own title and length; the file's aren't its.
        let files: Vec<(PathBuf, bool)> = which.iter().filter_map(|i| self.playlist.entries.get(*i)).filter(|e| e.url.is_none()).map(|e| (e.path.clone(), e.start == 0.0 && e.end.is_none())).collect();
        let work = move || -> Vec<(PathBuf, Option<Entry>)> { files.into_iter().filter(|(p, _)| p.exists()).map(|(p, whole)| (p.clone(), whole.then(|| Entry::read(&p)))).collect() };
        self.soon(work, |app, read| {
            let n = read.len();
            // By the file: the list may have changed since.
            let fresh: std::collections::HashMap<PathBuf, Entry> = read.into_iter().filter_map(|(p, e)| Some((p, e?))).collect();
            for e in app.playlist.entries.iter_mut().filter(|e| e.url.is_none() && e.start == 0.0 && e.end.is_none()) {
                if let Some(f) = fresh.get(&e.path) {
                    *e = Entry { spoken: e.spoken, ..f.clone() };
                }
            }
            app.say_f(if n == 1 { "READ INFO ON {} FILE" } else { "READ INFO ON {} FILES" }, &[&n]);
            app.update_title();
            app.sync_playlist();
        });
    }

    fn sort_playlist(&mut self, how: playlist::Sort) {
        self.keep_for_undo();
        self.playlist.sort(how);
        self.pl.selected.clear();
        self.reordered();
    }

    /// After the list changes order: the engine's queued next track may
    /// no longer be next, so line up the right one.
    fn reordered(&mut self) {
        let at = self.playlist.current;
        self.relink(true, self.playlist.after(at));
    }

    /// The engine's tracks matched to the changed list: the playing one to
    /// the current row (unless it was removed), then `next` lined up.
    fn relink(&mut self, playing: bool, next: Option<usize>) {
        let active = self.main.state != PlayState::Stopped || self.player.queued_track().is_some();
        // Ids only grow: the newest of the loaded track and the one heard.
        let id = self.player.status().track.max(self.loaded);
        self.ids.clear();
        if let Some(id) = id.filter(|_| playing) {
            self.ids.insert(id, self.playlist.current);
        }
        if active && !self.queue_first(self.playlist.current, next) {
            self.player.unqueue();
        }
        self.sync_playlist();
    }

    /// Playlists saved in Gamp's folder (LIST › Save list), by name.
    fn saved_playlists(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(self.data_dir.join("playlists"))
            .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| playlist::is_list(p)).collect())
            .unwrap_or_default();
        out.sort_by_key(|p| p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase());
        out
    }

    fn save_playlist(&mut self) {
        self.ask(Ask::SavePlaylist);
    }

    fn playlist_saved(&mut self, path: PathBuf) {
        let path = with_ending(path, "m3u8");
        match gamp_core::store::write_beside(&path, self.m3u().as_bytes(), false) {
            Ok(()) => self.say_f("SAVED PLAYLIST: {}", &[&path.file_stem().unwrap_or_default().to_string_lossy()]),
            Err(e) => self.cant_save("playlist", &e),
        }
    }

    /// The playlist as extended M3U. Network tracks are written as links
    /// to this app's server, which plays them while Gamp runs.
    pub(crate) fn m3u(&self) -> String {
        let port = self.backend.as_ref().map(|b| b.port).unwrap_or(8742);
        let mut out = String::from("#EXTM3U\n");
        for e in &self.playlist.entries {
            let place = match &e.url {
                Some(u) => format!("http://127.0.0.1:{port}{u}"),
                None => e.path.display().to_string(),
            };
            if e.start > 0.0 || e.end.is_some() {
                out.push_str(&format!("#EXTGAMP-PART:{:.3},{}\n", e.start, e.end.map(|x| format!("{x:.3}")).unwrap_or_default()));
            }
            out.push_str(&format!("#EXTINF:{},{}\n{}\n", e.duration.map(|d| d.round() as i64).unwrap_or(-1), e.display().replace(['\r', '\n'], " "), place));
        }
        out
    }

    fn resize_playlist(&mut self) {
        let Some(r) = &self.resize else { return };
        let Some(w) = self.win(Kind::Playlist) else { return };
        let now = w.global_cursor();
        let scale = w.scale() * self.zoom();
        let dw = ((now.0 - r.start.0) / scale) as i32;
        let dh = ((now.1 - r.start.1) / scale) as i32;
        if self.pl.shade {
            let (nw, _) = plw::snap_size(r.size.0 as i32 + dw, plw::MIN_HEIGHT as i32);
            self.pl.width = nw;
        } else {
            let (nw, nh) = plw::snap_size(r.size.0 as i32 + dw, r.size.1 as i32 + dh);
            if (nw, nh) == (self.pl.width, self.pl.height) {
                return;
            }
            self.pl.width = nw;
            self.pl.height = nh;
        }
        self.pl.top = self.pl.top.min(self.pl.max_top());
        self.resize_window(Kind::Playlist);
    }

    fn resize_library(&mut self) {
        let Some(r) = &self.resize else { return };
        let Some(w) = self.win(Kind::Library) else { return };
        let now = w.global_cursor();
        let scale = w.scale() * self.zoom();
        let nw = (r.size.0 as f64 + (now.0 - r.start.0) / scale).max(gamp_ui::library_window::MIN_WIDTH as f64) as u32;
        let nh = (r.size.1 as f64 + (now.1 - r.start.1) / scale).max(gamp_ui::library_window::MIN_HEIGHT as f64) as u32;
        // Winamp's steps: 25 wide, 29 high.
        let (nw, nh) = (275 + (nw.saturating_sub(275) + 12) / 25 * 25, 116 + (nh.saturating_sub(116) + 14) / 29 * 29);
        if (nw, nh) != (self.lib.view.width, self.lib.view.height) {
            self.lib.view.width = nw.max(gamp_ui::library_window::MIN_WIDTH);
            self.lib.view.height = nh.max(gamp_ui::library_window::MIN_HEIGHT);
            let v = &mut self.lib.view;
            v.table.top = v.table.top.min(v.max_top());
            v.tree_top = v.tree_top.min(v.tree.len().saturating_sub(v.tree_rows()));
            self.resize_window(Kind::Library);
        }
    }

    pub fn wheel(&mut self, k: Kind, lines: f64) {
        let list = matches!(k, Kind::Library | Kind::Jump | Kind::Playlist) || k == Kind::Vis && self.drop.finding;
        // The lists move by whole rows, three to a line: a slow finger's small steps add up.
        let lines = if list {
            let before = self.wheel_rest.take().filter(|(w, r)| *w == k && r * lines >= 0.0).map_or(0.0, |r| r.1);
            let rows = before + lines * 3.0;
            self.wheel_rest = Some((k, rows - rows.trunc()));
            if rows.trunc() == 0.0 {
                return;
            }
            rows.trunc() / 3.0
        } else {
            lines
        };
        match k {
            Kind::Library => self.lib_wheel(lines),
            Kind::Jump => self.jump_wheel(lines),
            Kind::Vis if self.drop_wheel(lines) => {}
            Kind::Playlist => {
                let top = self.pl.top as isize - (lines * 3.0).round() as isize;
                self.pl.top = top.clamp(0, self.pl.max_top() as isize) as usize;
                self.mark(Kind::Playlist);
            }
            _ => {
                self.set_volume(self.main.volume + (lines * 0.02) as f32, false);
            }
        }
    }

    // ---- menus --------------------------------------------------------------

    pub(crate) fn skins(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(self.data_dir.join("skins"))
            .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wsz") || e.eq_ignore_ascii_case("zip"))).collect())
            .unwrap_or_default();
        out.sort();
        out
    }

    fn vis_menu(&self) -> Vec<Item> {
        let m = self.main.vis_mode;
        vec![
            Item::action("vis:analyzer", "Spectrum analyzer").checked(m == VisMode::Analyzer),
            Item::action("vis:scope", "Oscilloscope").checked(m == VisMode::Oscilloscope),
            Item::action("vis:off", "Off").checked(m == VisMode::Off),
        ]
    }

    /// A new GitHub issue, filled in with the last error, the version and
    /// the system; the browser shows it all before anything is sent.
    pub fn report_url(&self) -> String {
        // Percent-encoding, as a URL query wants it.
        let enc = |t: &str| t.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
        let version = env!("CARGO_PKG_VERSION");
        let title = match &self.last_error {
            Some(e) => e.chars().take(80).collect::<String>(),
            None => format!("Problem with Gamp {version}"),
        };
        let said = self.last_error.as_deref().unwrap_or("(no error message)");
        let body = format!(
            "**What happened**\nWhat you did, what you expected, and what Gamp did instead:\n\n\n**Gamp said**\n{said}\n\n**Where**\nGamp {version} on {} ({})",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        format!("https://github.com/gworkshopapps/g-amp/issues/new?labels=bug&title={}&body={}", enc(&title), enc(&body))
    }

    #[cfg(test)]
    pub fn main_menu_has(&self, label: &str) -> bool {
        fn has(items: &[Item], label: &str) -> bool {
            items.iter().any(|i| match i {
                Item::Action { label: l, .. } => l == label,
                Item::Submenu { items, .. } => has(items, label),
                _ => false,
            })
        }
        has(&self.main_menu(), label)
    }

    pub fn main_menu(&self) -> Vec<Item> {
        let museum = self.data_dir.join(crate::library::MUSEUM_DIR);
        let mut skins = vec![Item::action("skin:load", "Load skin…"), Item::action("skin:museum", "Skin Museum…"), Item::action("skin:surprise", "Surprise me")];
        // A museum skin you like: keep it in this menu.
        if self.skin_path.as_ref().is_some_and(|p| p.starts_with(&museum)) {
            skins.push(Item::action("skin:keep", "Keep this skin"));
        }
        skins.push(Item::Separator);
        skins.push(Item::action("skin:modern", "GAMP Modern").checked(self.skin_path.is_none() && self.modern));
        skins.push(Item::action("skin:default", "Original skin (GAMP Classic)").checked(self.skin_path.is_none() && !self.modern));
        for p in self.skins() {
            let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            skins.push(Item::action(format!("skin:{}", p.display()), name).checked(self.skin_path.as_ref() == Some(&p)));
        }
        let mut items = vec![
            Item::action("about", "About Gamp…"),
            Item::action("help", "Help…"),
            Item::action("report", match &self.last_error {
                Some(e) => tf("Report a problem… ({})", &[&e.chars().take(28).collect::<String>().trim_end()]),
                None => "Report a problem…".into(),
            }),
            Item::submenu("Donate", vec![Item::action("donate", "Donate…"), Item::action("donate:hide", "Hide this")]),
            Item::Separator,
            Item::action("open:file", "Play file…"),
            Item::action("open:folder", "Play folder…"),
            Item::action("jump", "Jump to file…"),
            Item::action("info", "File info…"),
            Item::action("fav:playing", "Add what's playing to Favorites"),
            Item::Separator,
            Item::action("win:main", "Main window").checked(true),
            Item::action("win:playlist", "Playlist editor").checked(self.main.playlist_open),
            Item::action("win:eq", "Equalizer").checked(self.main.eq_open),
            Item::action("win:vis", "G-Drop visualizer").checked(self.drop_visible()),
            Item::action("win:library", "Media Library").checked(self.wins.get(&Kind::Library).is_some_and(|w| w.visible)),
            Item::action("win:gather", "Gather windows"),
            Item::Separator,
            Item::submenu("Skins", skins),
            Item::submenu(
                "Options",
                vec![
                    Item::action("opt:top", "Always on top").checked(self.on_top),
                    Item::action("opt:double", "Double size").checked(self.size == 2.0),
                    Item::submenu("Size", SIZES.iter().map(|&(z, label)| Item::action(format!("size:{z}"), label).checked(self.size == z)).collect()),
                    Item::Separator,
                    Item::action("opt:stopafter", "Stop after current track").checked(self.stop_after),
                    Item::submenu(self.sleep_label(), [0, 15, 30, 45, 60, 90].iter().map(|&m| Item::action(format!("sleep:{m}"), if m == 0 { "Off".to_owned() } else { tf("{} minutes", &[&m]) }).checked(m == 0 && self.sleep_at.is_none())).collect()),
                    Item::submenu("Crossfade", [0.0f32, 2.0, 4.0, 6.0, 8.0, 10.0].iter().map(|&x| Item::action(format!("xfade:{x}"), if x == 0.0 { "Off".to_owned() } else { tf("{} seconds", &[&x]) }).checked(self.crossfade == x)).chain([Item::Separator, Item::action("xfade:skips", "Also on Next and Previous").checked(self.crossfade_skips)]).collect()),
                    Item::submenu("ReplayGain", {
                        let mut rg = vec![
                            Item::action("rg:0", "Off").checked(self.rg.0 == 0),
                            Item::action("rg:1", "Track").checked(self.rg.0 == 1),
                            Item::action("rg:2", "Album").checked(self.rg.0 == 2),
                            Item::Separator,
                        ];
                        rg.extend([-6.0f32, -3.0, 0.0, 3.0, 6.0].iter().map(|&db| Item::action(format!("rglevel:{db}"), tf("Level {} dB", &[&format!("{db:+}")])).checked(self.rg.1 == db)));
                        rg
                    }),
                    Item::Separator,
                    Item::action("opt:elapsed", "Time elapsed").checked(!self.main.show_remaining),
                    Item::action("opt:remaining", "Time remaining").checked(self.main.show_remaining),
                    Item::Separator,
                    Item::submenu("Language", {
                        let mut langs = vec![Item::action("lang:auto", "Same as the system").checked(self.lang.is_none()), Item::Separator];
                        langs.extend(gamp_ui::lang::LANGS.iter().map(|&(code, name)| Item::action(format!("lang:{code}"), name).checked(self.lang.as_deref() == Some(code))));
                        langs
                    }),
                    Item::action("keys:open", "Keyboard shortcuts…"),
                    Item::action("donate", "Donate…"),
                    Item::Separator,
                    Item::action("discord", "Show what's playing in Discord").checked(self.social.accounts.discord),
                    Item::action("mcp", "Let AI assistants control Gamp").checked(self.mcp_on),
                    Item::action("stats", "Help improve Gamp: send usage and problem reports").checked(!self.stats_off),
                    Item::action("forget", "Delete my data…"),
                ],
            ),
            Item::submenu(
                "Playback",
                vec![
                    Item::action("play:prev", "Previous"),
                    Item::action("play:play", "Play"),
                    Item::action("play:pause", "Pause"),
                    Item::action("play:stop", "Stop"),
                    Item::action("play:next", "Next"),
                    Item::Separator,
                    Item::action("play:back", "Back 5 seconds"),
                    Item::action("play:fwd", "Forward 5 seconds"),
                    Item::action("play:back30", "Back 30 seconds"),
                    Item::action("play:fwd30", "Forward 30 seconds"),
                    Item::submenu("Speed (podcasts and audiobooks)", SPEEDS.iter().map(|&x| Item::action(format!("speed:{x}"), format!("{x}×")).checked(self.speed == x)).collect()),
                    Item::Separator,
                    Item::action("play:repeat", "Repeat").checked(self.main.repeat),
                    Item::action("play:shuffle", "Shuffle").checked(self.main.shuffle),
                ],
            ),
            Item::submenu("Visualization", self.vis_menu()),
            Item::Separator,
            match &self.update {
                Some(r) => Item::action("update:install", tf("Update to Gamp {}…", &[&r.version])),
                None => Item::action("update:check", "Check for updates…"),
            },
            Item::action("exit", "Exit"),
        ];
        // Discord's toggle, only in builds that can talk to it.
        if !gamp_core::discord::available() {
            for i in items.iter_mut() {
                if let Item::Submenu { items: sub, .. } = i {
                    sub.retain(|x| !matches!(x, Item::Action { id, .. } if id == "discord"));
                }
            }
        }
        if self.donate_hidden {
            items.remove(3);
        }
        if !self.undo.is_empty() {
            items.insert(0, Item::action("pl:undo", "Undo playlist change"));
        }
        items
    }

    /// Spoken word's speed: kept, and the one playing changes now.
    pub(crate) fn set_speed(&mut self, x: f32) {
        self.speed = x.clamp(0.5, 3.0);
        if self.playlist.current().is_some_and(|e| e.spoken) {
            self.player.set_speed(self.speed);
        }
        // The next chapter's file is lined up already, with the speed of before.
        let next = self.playlist.after(self.playlist.current).and_then(|i| self.playlist.entries.get(i));
        if next.is_some_and(|e| e.spoken) && self.player.queued_track().is_some() {
            self.player.unqueue();
            self.line_up();
        }
        let x = self.speed;
        self.say_f("SPEED: {}X", &[&x]);
    }

    /// "Sleep timer", with the time left while it runs.
    fn sleep_label(&self) -> String {
        match self.sleep_at {
            Some((at, _)) => tf("Sleep timer ({} min left)", &[&((at.saturating_duration_since(Instant::now()).as_secs() + 59) / 60)]),
            None => "Sleep timer".into(),
        }
    }

    fn preset_menu(&self) -> Vec<Item> {
        let mut load: Vec<Item> = eq_window::PRESETS.iter().map(|(name, _)| Item::action(format!("preset:{name}"), *name)).collect();
        load.insert(0, Item::Separator);
        load.insert(0, Item::action("preset:flat", "Flat (reset)"));
        let saved = eqf::saved(&self.data_dir.join("presets"));
        if !saved.is_empty() {
            load.push(Item::Separator);
            load.extend(saved.into_iter().map(|(path, p)| Item::action(format!("eqf:{}", path.display()), p.name)));
        }
        load.push(Item::Separator);
        load.push(Item::action("preset:file", "From file…"));
        vec![Item::submenu("Load", load), Item::action("preset:save", "Save…"), Item::action("preset:flat", "Reset")]
    }

    fn use_preset(&mut self, p: &eqf::Preset) {
        self.eq.preamp = p.preamp;
        self.eq.bands = p.bands;
        self.apply_eq();
    }

    /// Opens a Winamp `.eqf` preset or `.q1` library: its presets are kept
    /// with the saved ones (so they're in the menu) and the first is used.
    fn import_presets(&mut self, path: &std::path::Path) {
        let (file, path) = (path.to_path_buf(), path.to_path_buf());
        let was = (self.eq.preamp, self.eq.bands);
        self.soon(move || std::fs::read(file).map(|b| eqf::parse(&b)).unwrap_or_default(), move |app, presets| app.presets_read(&path, presets, was));
    }

    fn presets_read(&mut self, path: &std::path::Path, presets: Vec<eqf::Preset>, was: (f32, [f32; 10])) {
        let Some(first) = presets.first().cloned() else {
            self.say("NOT AN EQUALIZER PRESET FILE");
            return;
        };
        let dir = self.data_dir.join("presets");
        let fallback = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut kept = 0;
        // (The biggest library on the web has some 200.)
        for (i, p) in presets.iter().enumerate().take(1000) {
            let mut name: String = p.name.chars().map(|c| if r#"/\:*?"<>|"#.contains(c) || c.is_control() { '-' } else { c }).collect();
            if name.trim().is_empty() {
                name = if presets.len() == 1 { fallback.clone() } else { format!("{fallback} {}", i + 1) };
            }
            // As long as a file name may be.
            let end = name.trim().char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|e| *e <= 200).last().unwrap_or(0);
            let bytes = eqf::write(p);
            // (Not flushed to the disk one by one: hundreds would take seconds, and the library is still there.)
            kept += usize::from(keep_as(&dir, &format!("{}.eqf", name.trim()[..end].trim_end()), &bytes, |to| std::fs::write(to, &bytes)).is_some());
        }
        // (From a slow drive: another may have been chosen meanwhile.)
        if (self.eq.preamp, self.eq.bands) == was {
            self.use_preset(&first);
        }
        if presets.len() == 1 { self.say_f("PRESET: {}", &[&first.name]) } else { self.say_f("ADDED {} PRESETS", &[&kept]) }
    }

    fn save_preset(&mut self) {
        self.ask(Ask::SavePreset);
    }

    fn preset_saved(&mut self, path: PathBuf) {
        let path = with_ending(path, "eqf");
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::write(&path, eqf::write(&eqf::Preset { name: name.clone(), preamp: self.eq.preamp, bands: self.eq.bands })) {
            Ok(()) => self.say_f("SAVED PRESET: {}", &[&name]),
            Err(e) => self.say_f("COULDN'T SAVE THE PRESET: {}", &[&e]),
        }
    }

    pub(crate) fn open_menu(&mut self, items: Vec<Item>, at: (i32, i32), el: Option<&ActiveEventLoop>) {
        self.close_menus();
        self.menu_still = None;
        self.push_menu(items, at, el);
    }

    fn push_menu(&mut self, mut items: Vec<Item>, at: (i32, i32), el: Option<&ActiveEventLoop>) {
        self.key_hints(&mut items);
        let z = self.zoom();
        // Kept on the display it opens on: too long a list goes on in "More",
        // and one past the bottom or right edge moves up or left.
        let mut at = at;
        let mut items = items;
        let sf = self.win(Kind::Main).and_then(|w| w.window.as_ref()).map_or(1.0, |w| w.scale_factor());
        let per = z * crate::win::units(sf);
        let screens = self.screens();
        if let Some(s) = screens.iter().find(|s| at.0 >= s.x && at.0 < s.right() && at.1 >= s.y && at.1 < s.bottom()).or(screens.first()) {
            items = fit_menu(items, (s.h as f64 / per) as u32);
            let (w, h) = menu::size(&items);
            let (w, h) = ((w as f64 * per) as i32, (h as f64 * per) as i32);
            at.0 = at.0.min(s.right() - w).max(s.x);
            at.1 = at.1.min(s.bottom() - h).max(s.y);
        }
        let (w, h) = menu::size(&items);
        let win = Win::open(el, "Gamp menu", LogicalSize::new((w as f64 * z).round() as u32, (h as f64 * z).round() as u32), at, true);
        // (On Linux a menu takes no focus: see Win::open.)
        if let Some(window) = win.window.as_ref().filter(|_| !MENUS_UNFOCUSED) {
            window.focus_window();
        }
        self.menu_opened = Instant::now();
        self.menus.push(MenuLevel { items, hover: None, win, child_of: None });
        let i = self.menus.len() - 1;
        self.mark(Kind::Menu(i));
    }

    pub fn close_menus(&mut self) {
        self.menus.clear();
    }

    pub fn menu_lost_focus(&mut self, k: Kind) {
        // Moving into a sub-menu shifts focus between our own menus; only
        // close when none of them has it.
        if let Kind::Menu(_) = k {
            let any_focused = self.menus.iter().any(|m| m.win.window.as_ref().is_some_and(|w| w.has_focus()));
            if !any_focused {
                self.close_menus();
            }
        }
    }

    fn menu_hover(&mut self, level: usize, x: i32, y: i32, el: Option<&ActiveEventLoop>) {
        let Some(m) = self.menus.get_mut(level) else { return };
        let width = m.win.frame.layout_size().0 as i32;
        let hover = menu::hit(&m.items, x, y, width);
        if hover == m.hover {
            return;
        }
        m.hover = hover;
        m.win.dirty = true;
        // Hovering a sub-menu opens it beside the item.
        self.menus.truncate(level + 1);
        if let Some(i) = hover {
            self.menu_sub(level, i, el);
        }
    }

    /// The keys go to this menu's window (Linux: to the window behind it, as ever).
    pub(crate) fn menu_focus(&self, level: usize) {
        if let Some(w) = self.menus.get(level).and_then(|m| m.win.window.as_ref()).filter(|_| !MENUS_UNFOCUSED) {
            w.focus_window();
        }
    }

    /// Opens the sub-menu at item `i` beside it.
    pub(crate) fn menu_sub(&mut self, level: usize, i: usize, el: Option<&ActiveEventLoop>) {
        let m = &self.menus[level];
        let width = m.win.frame.layout_size().0 as i32;
        {
            if let Item::Submenu { items, .. } = &m.items[i] {
                let scale = m.win.scale() * self.size;
                let at = (m.win.pos.0 + ((width - 3) as f64 * scale) as i32, m.win.pos.1 + (menu::item_top(&m.items, i) as f64 * scale) as i32 - (3.0 * scale) as i32);
                let (mut at, left, mut items) = (at, m.win.pos.0, items.clone());
                self.key_hints(&mut items);
                // No room at the right: on the other side, not over the menu it belongs to.
                let w = (menu::size(&items).0 as f64 * scale) as i32;
                let screens = self.screens();
                if let Some(s) = screens.iter().find(|s| left >= s.x && left < s.right()) {
                    let other = left - w + (3.0 * scale) as i32;
                    if at.0 + w > s.right() && other >= s.x {
                        at.0 = other;
                    }
                }
                self.menus[level].child_of = Some(i);
                self.push_menu(items, at, el);
            }
        }
    }

    fn menu_release(&mut self, level: usize, el: Option<&ActiveEventLoop>) {
        let Some(m) = self.menus.get(level) else { return };
        let (x, y) = m.win.cursor;
        let Some(i) = menu::hit(&m.items, x, y, m.win.frame.layout_size().0 as i32) else { return };
        match m.items[i].clone() {
            Item::Action { id, enabled: true, .. } => {
                self.close_menus();
                self.menu_action(&id, el);
            }
            _ => {}
        }
    }

    pub fn menu_action(&mut self, id: &str, _el: Option<&ActiveEventLoop>) {
        match id {
            "about" => self.say(concat!("GAMP ", env!("CARGO_PKG_VERSION"), " - FILLINTHE/G-AMP")),
            // The guide lives on the website, so it stays current.
            "help" => crate::backend::open_in_browser(&match gamp_ui::lang::code() {
                "en" => "https://gampapp.com/manual/".to_string(),
                c => format!("https://gampapp.com/{}/manual/", c.to_lowercase()),
            }),
            "stats" => {
                self.stats_off = !self.stats_off;
                self.stats_told = true;
                self.stats_words = true;
            }
            "forget" => self.ask(Ask::Forget),
            "donate:hide" => self.donate_hidden = true,
            "donate" => crate::backend::open_in_browser("https://donate.stripe.com/eVqdRb8kv3XW08LcNaaEE04"),
            "report" => {
                crate::backend::open_in_browser(&self.report_url());
                self.say("REPORT: FILL IN WHAT HAPPENED IN YOUR BROWSER");
            }
            "open:file" => self.pick_files(true),
            "open:folder" => self.pick_folder(true),
            "win:playlist" => self.toggle_window(Kind::Playlist),
            "win:eq" => self.toggle_window(Kind::Eq),
            "win:library" => self.toggle_window(Kind::Library),
            "win:vis" => self.toggle_window(Kind::Vis),
            "win:main" | "win:gather" => self.gather(),
            "jump" => self.jump_toggle(),
            "info" => self.info_show_selected(),
            "skin:load" => self.ask(Ask::SkinFile),
            "skin:modern" => {
                self.modern = true;
                self.load_skin(None);
                self.say("SKIN: GAMP MODERN");
            }
            "skin:default" => {
                self.modern = false;
                self.load_skin(None);
                self.say("SKIN: ORIGINAL");
            }
            "skin:museum" => self.skin_museum(),
            "skin:surprise" => self.skin_fetch(None),
            "skin:keep" => {
                if let Some(p) = self.skin_path.clone() {
                    let name = p.file_name().unwrap_or_default().to_string_lossy();
                    if let Some(kept) = std::fs::read(&p).ok().and_then(|b| keep(&self.data_dir.join("skins"), &name, &b)) {
                        self.skin_path = Some(kept);
                        self.say("SKIN KEPT IN THE SKINS MENU");
                    }
                }
            }
            "lib:skin" => {
                let first = self.lib.view.table.selected.first().and_then(|i| self.lib.items.get(*i)).cloned();
                if first.is_some() {
                    self.skin_fetch(first);
                }
            }
            "opt:top" => self.toggle_on_top(),
            "keys:open" => self.keys_open(),
            "lang:auto" => self.set_lang(None),
            other if other.starts_with("lang:") => self.set_lang(Some(other["lang:".len()..].to_owned())),
            "opt:double" => self.toggle_double(),
            "opt:stopafter" => self.toggle_stop_after(),
            "play:back30" => self.seek_by(-30.0),
            "play:fwd30" => self.seek_by(30.0),
            "mcp" => {
                self.mcp_on = !self.mcp_on;
                self.save_session();
            }
            "discord" => {
                self.social.accounts.discord = !self.social.accounts.discord;
                self.social.save();
            }
            id if id.starts_with("speed:") => {
                if let Ok(x) = id[6..].parse::<f32>() {
                    self.set_speed(x);
                }
            }
            "xfade:skips" => {
                self.crossfade_skips = !self.crossfade_skips;
                if self.crossfade_skips && self.crossfade == 0.0 {
                    self.menu_action("xfade:4", None);
                }
            }
            id if id.starts_with("xfade:") => {
                if let Ok(x) = id[6..].parse::<f32>() {
                    self.crossfade = x;
                    self.player.set_crossfade(x);
                    if x == 0.0 { self.say("CROSSFADE: OFF") } else { self.say_f("CROSSFADE: {} SECONDS", &[&x]) }
                }
            }
            id if id.starts_with("rg:") => {
                self.rg.0 = id[3..].parse().unwrap_or(1);
                gamp_audio::set_replay_gain(self.rg.0, self.rg.1);
                self.say(["REPLAYGAIN: OFF", "REPLAYGAIN: TRACK", "REPLAYGAIN: ALBUM"][self.rg.0.min(2) as usize]);
            }
            id if id.starts_with("rglevel:") => {
                self.rg.1 = id[8..].parse().unwrap_or(0.0);
                gamp_audio::set_replay_gain(self.rg.0, self.rg.1);
                self.say_f("REPLAYGAIN LEVEL: {} DB", &[&format!("{:+}", self.rg.1)]);
            }
            "opt:elapsed" => self.main.show_remaining = false,
            "opt:remaining" => self.main.show_remaining = true,
            "play:prev" => self.step(false),
            "play:toggle" if self.player.status().state == State::Stopped => self.play(),
            "play:toggle" => self.pause(),
            "play:fadestop" => self.fade_stop(),
            "vol:up" => self.set_volume(self.main.volume + 0.02, false),
            "vol:down" => self.set_volume(self.main.volume - 0.02, false),
            "opt:time" => self.main.show_remaining = !self.main.show_remaining,
            "zoom:in" => self.zoom_step(1),
            "zoom:out" => self.zoom_step(-1),
            "zoom:reset" => self.zoom_step(-100),
            "play:play" => self.play(),
            "play:pause" => self.pause(),
            "play:stop" => self.stop(),
            "play:next" => self.step(true),
            "play:back" => self.seek_by(-5.0),
            "play:fwd" => self.seek_by(5.0),
            "play:repeat" => self.set_repeat(!self.main.repeat),
            "play:shuffle" => self.set_shuffle(!self.main.shuffle),
            "vis:analyzer" => self.main.vis_mode = VisMode::Analyzer,
            "vis:scope" => self.main.vis_mode = VisMode::Oscilloscope,
            "vis:off" => self.main.vis_mode = VisMode::Off,
            "exit" => self.close(),
            "misc:html" => self.html_playlist(),
            "list:file" => self.ask(Ask::PlaylistFile),
            "drop:find" => self.drop_find(true),
            "drop:full" => self.drop_fullscreen(!self.drop.fullscreen),
            "drop:next" => self.drop_step(|e| e.next(false)),
            "drop:back" => self.drop_step(|e| e.back()),
            "drop:random" => self.drop_step(|e| e.random(false)),
            "drop:cycle" => self.drop_cycle(!self.drop.engine.auto),
            "lib:play" => self.lib_button("play"),
            "lib:enqueue" => self.lib_button("enqueue"),
            "lib:artist" => self.lib_artist(),
            "lib:fav" => self.lib_button("action:fav:add"),
            "pl:fav" => self.favorite(&self.pl.selected.clone()),
            "fav:playing" => self.favorite(&BTreeSet::from([self.playlist.current])),
            "pl:remove" => self.remove_selected(),
            "pl:undo" => self.undo_playlist(),
            "pl:clear" => self.clear_playlist(),
            "lib:unfav" => self.lib_button("action:fav:remove"),
            "misc:reread" => self.reread_selected(),
            id if id.starts_with("sort:") => {
                if let Some(how) = playlist::Sort::from_id(id) {
                    self.sort_playlist(how);
                }
            }
            "update:check" => self.update_check(true),
            "update:install" => self.update_install(),
            "preset:save" => self.save_preset(),
            "preset:file" => self.ask(Ask::PresetFile),
            "preset:flat" => {
                self.eq.preamp = 0.0;
                self.eq.bands = [0.0; 10];
                self.apply_eq();
            }
            other => {
                if let Some(m) = other.strip_prefix("sleep:").and_then(|m| m.parse().ok()) {
                    self.set_sleep(m);
                } else if let Some(z) = other.strip_prefix("size:").and_then(|z| z.parse().ok()) {
                    self.set_size(z);
                } else if let Some(i) = other.strip_prefix("drop:preset:").and_then(|i| i.parse().ok()) {
                    self.drop_pick(i);
                } else if let Some(path) = other.strip_prefix("list:") {
                    self.open_files(vec![PathBuf::from(path)], true);
                } else if let Some(path) = other.strip_prefix("eqf:") {
                    if let Some(p) = std::fs::read(path).ok().and_then(|b| eqf::parse(&b).into_iter().next()) {
                        self.use_preset(&p);
                    }
                } else if let Some(path) = other.strip_prefix("skin:") {
                    self.load_skin(Some(PathBuf::from(path)));
                } else if let Some(name) = other.strip_prefix("preset:") {
                    if let Some((_, bands)) = eq_window::PRESETS.iter().find(|(n, _)| *n == name) {
                        self.eq.bands = *bands;
                        self.apply_eq();
                    }
                }
            }
        }
        self.mark_all();
    }

    // ---- keys -----------------------------------------------------------------

    /// Each menu item shows its command's key (the person's own).
    fn key_hints(&self, items: &mut [Item]) {
        for i in items {
            match i {
                Item::Action { id, shortcut, .. } => *shortcut = crate::keys::show(&self.keys.key(id)),
                Item::Submenu { items, .. } => self.key_hints(items),
                _ => {}
            }
        }
    }

    /// Winamp's keys, in any of the windows.
    pub fn key(&mut self, k: Kind, key: &Key, text: Option<&str>) {
        let bare = self.bare_key.take();
        let combo = crate::keys::combo(self.modifiers, bare.as_ref().unwrap_or(key));
        // Settings › Keyboard shortcuts is waiting for a new key.
        if self.key_capture.is_some() {
            if matches!(key, Key::Named(NamedKey::Escape)) {
                return self.key_pick(None);
            }
            if let Some(c) = &combo {
                self.key_pick(Some(c));
            }
            return;
        }
        let cmd = combo.as_deref().and_then(|c| self.keys.command(c));
        // Size keys work in every window, even while typing in a field.
        if let Some(z @ ("zoom:in" | "zoom:out" | "zoom:reset")) = cmd {
            return self.menu_action(z, None);
        }
        if k == Kind::Library && self.lib_key(key, text) {
            return;
        }
        // G-Drop's letters alone: ⌘H (hide) mustn't also pick a random preset.
        let plain = !(self.modifiers.control_key() || self.modifiers.super_key() || self.modifiers.alt_key());
        if k == Kind::Vis && self.drop_find_key(key, text) {
            return;
        }
        if k == Kind::Vis && plain && self.drop_key(key) {
            return;
        }
        if k == Kind::Jump {
            return self.jump_key(key, text);
        }
        if k == Kind::Info {
            return self.info_key(key, text);
        }
        let ctrl = self.modifiers.control_key() || self.modifiers.super_key();
        if !self.menus.is_empty() && matches!(key, Key::Named(NamedKey::Escape)) {
            self.close_menus();
            return;
        }
        if let Kind::Menu(_) = k {
            if matches!(key, Key::Named(NamedKey::Escape)) {
                self.close_menus();
            }
            return;
        }
        // The playlist's own keys come first.
        if k == Kind::Playlist {
            match key {
                Key::Character(c) if ctrl && c.eq_ignore_ascii_case("a") => {
                    self.pl.selected = (0..self.playlist.entries.len()).collect();
                    return self.mark_all();
                }
                Key::Named(NamedKey::ArrowUp) if !ctrl => return self.pl_cursor(-1),
                Key::Named(NamedKey::ArrowDown) if !ctrl => return self.pl_cursor(1),
                Key::Named(NamedKey::PageUp) => return self.pl_cursor(-(self.pl.visible_rows() as isize)),
                Key::Named(NamedKey::PageDown) => return self.pl_cursor(self.pl.visible_rows() as isize),
                Key::Named(NamedKey::Home) => return self.pl_cursor(isize::MIN / 2),
                Key::Named(NamedKey::End) => return self.pl_cursor(isize::MAX / 2),
                Key::Named(NamedKey::Delete | NamedKey::Backspace) => {
                    let first = self.pl.selected.first().copied();
                    self.remove_selected();
                    // The row that took its place, to go on from there.
                    if let (Some(i), Some(last)) = (first, self.playlist.entries.len().checked_sub(1)) {
                        self.pl.selected = BTreeSet::from([i.min(last)]);
                        self.pl_anchor = Some(i.min(last));
                        self.pl.reveal(i.min(last));
                        self.sync_playlist();
                    }
                    return self.mark_all();
                }
                Key::Named(NamedKey::Enter) => {
                    if let Some(i) = self.pl.selected.iter().next().copied() {
                        self.play_index(i);
                    }
                    return self.mark_all();
                }
                _ => {}
            }
        }
        if cmd.is_none() && ctrl && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("z")) {
            self.undo_playlist();
        } else if matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("q")) && self.modifiers.super_key() {
            self.close();
        } else if let Some(id) = cmd {
            self.menu_action(id, None);
        }
        self.mark_all();
    }

    fn pl_cursor(&mut self, d: isize) {
        let n = self.playlist.entries.len();
        if n == 0 {
            return;
        }
        let at = self.pl.selected.iter().next().copied().unwrap_or(self.playlist.current) as isize;
        let next = (at + d).clamp(0, n as isize - 1) as usize;
        self.pl.selected = BTreeSet::from([next]);
        self.pl.reveal(next);
        self.sync_playlist();
    }

    /// The field being typed in, in window `k`.
    pub(crate) fn typing_in(&mut self, k: Kind) -> Option<&mut gamp_ui::library_window::Field> {
        match k {
            Kind::Library => match self.lib.focus.as_deref()? {
                "search" => Some(&mut self.lib.view.search),
                id => self.lib.fields.get_mut(id),
            },
            Kind::Jump => Some(&mut self.jump.view.search),
            Kind::Info => self.info.focus.and_then(|i| self.info.view.fields.get_mut(i)).map(|(_, f)| f),
            Kind::Vis if self.drop.finding => Some(&mut self.drop.find),
            _ => None,
        }
    }

    /// The input method is on only in a field that takes words: everywhere
    /// else a key is a command, and must not become the start of one.
    pub(crate) fn ime_tick(&mut self) {
        for k in [Kind::Library, Kind::Jump, Kind::Info, Kind::Vis] {
            let on = self.typing_in(k).is_some_and(|f| !f.password);
            let Some(w) = self.wins.get_mut(&k) else { continue };
            // (A pass later: winit has made the new input context by then.)
            let new = std::mem::take(&mut w.ime_new);
            #[cfg(target_os = "linux")]
            if let Some(win) = w.window.as_ref().filter(|_| new) {
                crate::win::x11_refocus(win);
            }
            if w.ime == on {
                if new {
                    self.ime_place(k);
                }
                continue;
            }
            w.ime = on;
            w.ime_new = on;
            if let Some(win) = &w.window {
                win.set_ime_allowed(on);
            }
            if !on {
                self.lib.fields.values_mut().chain([&mut self.lib.view.search, &mut self.jump.view.search, &mut self.drop.find]).for_each(|f| f.composing.clear());
            }
        }
    }

    pub fn ime(&mut self, k: Kind, e: winit::event::Ime) {
        use winit::event::Ime;
        let (composing, done) = match e {
            Ime::Preedit(t, _) => (t, None),
            Ime::Commit(t) => (String::new(), Some(t)),
            Ime::Enabled | Ime::Disabled => (String::new(), None),
        };
        let Some(f) = self.typing_in(k) else { return };
        f.composing = composing;
        if let Some(t) = done {
            // As if typed: it filters lists and the like.
            self.key(k, &Key::Unidentified(winit::keyboard::NativeKey::Unidentified), Some(&t));
        }
        if k == Kind::Library && self.lib.view.form.is_some() {
            self.lib_form();
        }
        self.ime_place(k);
        self.mark(k);
    }

    /// Where the system puts its list of words: at the field.
    fn ime_place(&self, k: Kind) {
        use gamp_ui::library_window::Hot;
        let hots = match k {
            Kind::Library => &self.lib.hots,
            Kind::Vis => &self.drop.hots,
            Kind::Jump => &self.jump.hots,
            Kind::Info => &self.info.hots,
            _ => return,
        };
        let focus = match k {
            Kind::Library => self.lib.focus.as_deref().unwrap_or_default(),
            Kind::Info => self.info.focus.and_then(|i| self.info.view.fields.get(i)).map_or("", |(label, _)| label),
            _ => "search",
        };
        let field = hots.iter().find(|(h, _)| matches!(h, Hot::Form(i) if i == focus) || focus == "search" && *h == Hot::Search);
        if let (Some((_, r)), Some(win)) = (field, self.win(k).and_then(|w| w.window.as_ref())) {
            let z = self.zoom();
            win.set_ime_cursor_area(winit::dpi::LogicalPosition::new(r.0 as f64 * z, r.1 as f64 * z), winit::dpi::LogicalSize::new(r.2 as f64 * z, r.3 as f64 * z));
        }
    }

    pub fn set_focus(&mut self, k: Kind, focused: bool) {
        // One of the minimized windows is back: the others come along. (Not while they
        // go: the focus passes from one to the next.)
        let back = |w: &Win| w.window.as_ref().is_some_and(|w| w.is_minimized() != Some(true));
        let going = self.minimized.is_some_and(|t| t.elapsed() < Duration::from_secs(1));
        if focused && self.minimized.is_some() && !going && self.win(k).is_some_and(back) {
            self.minimized = None;
            for w in self.wins.iter().filter(|(o, w)| **o != k && w.visible).filter_map(|(_, w)| w.window.as_ref()) {
                w.set_minimized(false);
            }
        }
        // Linux menus have no focus to lose: they close when Gamp's windows lose theirs.
        if MENUS_UNFOCUSED && !focused && !matches!(k, Kind::Menu(_)) && self.menu_opened.elapsed() > Duration::from_millis(300) {
            self.close_menus();
        }
        match k {
            Kind::Main => self.main.focused = focused,
            Kind::Eq => self.eq.focused = focused,
            Kind::Playlist => self.pl.focused = focused,
            Kind::Library => self.lib.view.focused = focused,
            Kind::Vis => self.drop.focused = focused,
            Kind::Jump => {
                self.jump.view.focused = focused;
                self.jump.view.search.focused = focused;
            }
            Kind::Info => self.info.view.focused = focused,
            Kind::Menu(_) => {
                // (Linux says a new menu lost the focus it never had.)
                if !focused && !MENUS_UNFOCUSED {
                    self.menu_lost_focus(k);
                }
                return;
            }
        }
        // (Raised while they are minimized, a Mac brings them all back.)
        if focused && !going {
            self.raise_all(k);
        }
        if let Some(w) = self.win_mut(k) {
            (w.dirty, w.refocused) = (true, true);
        }
    }

    fn focused(&self, k: Kind) -> bool {
        match k {
            Kind::Main => self.main.focused,
            Kind::Eq => self.eq.focused,
            Kind::Playlist => self.pl.focused,
            Kind::Library => self.lib.view.focused,
            Kind::Vis => self.drop.focused,
            Kind::Jump => self.jump.view.focused,
            Kind::Info => self.info.view.focused,
            Kind::Menu(_) => false,
        }
    }

    /// The system's word on which window has the focus, not only its news: a
    /// "lost it" that never came left a title bar lit.
    fn focus_tick(&mut self) {
        let lit: Vec<Kind> = self.wins.iter().filter(|(k, w)| self.focused(**k) && w.window.as_ref().is_some_and(|w| !w.has_focus())).map(|(k, _)| *k).collect();
        for k in lit {
            self.set_focus(k, false);
        }
    }

    /// The open question comes in front of Gamp's windows again, a moment
    /// after them: winit only asks Windows to move them, and that comes later.
    #[cfg(windows)]
    fn question_later(&self) {
        if !self.asking.is_empty() {
            let on_top = self.on_top;
            std::thread::spawn(move || {
                for wait in [60, 250] {
                    std::thread::sleep(Duration::from_millis(wait));
                    crate::dialog::question_front(on_top);
                }
            });
        }
    }

    /// Like Winamp, the windows move as a group: clicking one brings every
    /// open window in front of other programs, the clicked one on top.
    fn raise_all(&self, top: Kind) {
        let others = self.wins.iter().filter(|(k, w)| **k != top && w.visible).map(|(_, w)| w);
        for w in others.chain(self.wins.get(&top)) {
            if let Some(w) = &w.window {
                crate::win::order_front(w, self.on_top);
            }
        }
        #[cfg(windows)]
        self.question_later();
    }

    pub fn dropped(&mut self, k: Kind, path: PathBuf) {
        self.drops.push(path);
        self.drop_target = Some(k);
    }

    /// A drop on the player replaces the playlist and plays it; a drop on
    /// the playlist adds to it.
    pub fn flush_drops(&mut self) {
        if self.drops.is_empty() {
            return;
        }
        let files = std::mem::take(&mut self.drops);
        let replace = self.drop_target.take() != Some(Kind::Playlist);
        self.open_files(files, replace);
    }

    pub fn moved(&mut self, k: Kind, p: winit::dpi::PhysicalPosition<i32>) {
        if let Some(w) = self.win_mut(k) {
            w.moved(p);
        }
    }
}

/// 125.0 → "2:05".
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Linux (X11): menus are override-redirect windows, which never get the focus.
const MENUS_UNFOCUSED: bool = cfg!(all(unix, not(target_os = "macos")));

/// A menu no taller than `max_h` (menu pixels): what doesn't fit goes on in "More".
fn fit_menu(items: Vec<Item>, max_h: u32) -> Vec<Item> {
    if menu::size(&items).1 <= max_h {
        return items;
    }
    let more = |rest| Item::submenu("More", rest);
    // (By heights alone: measuring every label again for each row took seconds with a thousand skins.)
    let room = max_h as i32 - menu::size(&[]).1 as i32 - more(Vec::new()).height();
    let (mut pages, mut h) = (vec![Vec::new()], 0);
    for i in items {
        if h + i.height() > room && h > 0 {
            pages.push(Vec::new());
            h = 0;
        }
        h += i.height();
        pages.last_mut().expect("one").push(i);
    }
    let last = pages.pop().unwrap_or_default();
    pages.into_iter().rev().fold(last, |rest, mut page| {
        page.push(more(rest));
        page
    })
}

/// The size Gamp starts with the first time: the biggest that leaves half the
/// screen free (`room`: how many player stacks fit above each other) and keeps
/// the pixels even (`scale`: the screen's own). Who has the system write
/// bigger (`text`) gets the next size, even if it takes most of the screen.
fn first_size(room: f64, scale: f64, text: f64) -> f64 {
    let fits = |s: &f64, share: f64| room >= s * share && (s * scale).fract() == 0.0;
    let size = [2.0, 1.5].into_iter().find(|s| fits(s, 2.0)).unwrap_or(1.0);
    [1.5, 2.0].into_iter().find(|s| text >= 1.2 && *s > size && fits(s, 1.2)).unwrap_or(size)
}

#[cfg(test)]
mod tests {

    use super::*;

    fn tone(path: &std::path::Path, secs: u32) {
        let rate = 22050u32;
        let frames = secs * rate;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(frames * 2).to_le_bytes());
        for i in 0..frames {
            let v = ((i as f32 * 0.06).sin() * 9000.0) as i16;
            b.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, b).unwrap();
    }

    fn at(app: &mut App, k: Kind, x: i32, y: i32) {
        let w = app.win_mut(k).unwrap();
        w.frame = gamp_ui::Frame::new(w.frame.width.max(1), w.frame.height.max(1));
        w.cursor = (x, y);
    }

    fn click(app: &mut App, k: Kind, x: i32, y: i32) {
        // Headless windows: draw once so frames have their real size.
        app.redraw(k);
        at(app, k, x, y);
        app.win_mut(k).unwrap().cursor = (x, y);
        app.press(k, None);
        app.release(k, None);
    }

    #[test]
    fn the_first_size_suits_the_screen() {
        // Heights a window can use, in the system's units, and the screen's scale.
        for (what, h, scale, want) in [("an old 1024 x 768", 738.0, 1.0, 1.0), ("a laptop", 900.0, 2.0, 1.0), ("Full HD", 1040.0, 1.0, 1.0), ("a 27-inch 5K", 1400.0, 2.0, 1.5), ("4K at 100%", 2120.0, 1.0, 2.0)] {
            assert_eq!(super::first_size(h / 406.0, scale, 1.0), want, "{what}");
        }
        // Large text: bigger, as long as it fits.
        for (h, scale, want) in [(738.0, 1.0, 1.0), (900.0, 2.0, 1.5), (1040.0, 1.0, 2.0), (1400.0, 2.0, 2.0)] {
            assert_eq!(super::first_size(h / 406.0, scale, 1.5), want, "{h} at {scale}");
        }
    }

    /// A covered window still shows that it lost the focus.
    #[test]
    fn a_title_bar_never_stays_lit() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.set_focus(Kind::Eq, true);
        for w in app.wins.values_mut() {
            (w.dirty, w.refocused) = (false, false);
        }
        app.occluded(Kind::Eq, true);
        app.mark(Kind::Eq);
        assert!(!app.dirty_kinds().contains(&Kind::Eq), "covered: not drawn");
        app.set_focus(Kind::Eq, false);
        assert!(!app.eq.focused && app.dirty_kinds().contains(&Kind::Eq));
    }

    /// Next fades over when asked to: between songs, not from or to a station
    /// or something spoken.
    #[test]
    fn next_fades_when_asked_to() {
        let dir = songs("fades", 3, 8);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        assert!(app.fades && !app.fades_to(&app.playlist.entries[1].clone()), "off at first");
        app.menu_action("xfade:skips", None);
        assert_eq!((app.crossfade, app.crossfade_skips), (4.0, true), "with a length, if there was none");
        let song = app.playlist.entries[1].clone();
        assert!(app.fades_to(&song));
        assert!(!app.fades_to(&Entry { live: true, ..song.clone() }) && !app.fades_to(&Entry { spoken: true, ..song.clone() }));
        let before = app.player.dropouts();
        assert!(app.main.elapsed > 0.0);
        app.step(true);
        assert_eq!(app.main.elapsed, 0.0, "the new song's place, not the old one's");
        settle(&mut app);
        app.step(true);
        app.step(false);
        settle(&mut app);
        assert_eq!((app.playlist.current, app.main.state), (1, PlayState::Playing));
        assert!(app.main.elapsed > 0.0 && app.player.dropouts() == before);
        // The last song of the list: Next leaves it playing.
        app.step(true);
        settle(&mut app);
        let at = app.main.elapsed;
        app.step(true);
        settle(&mut app);
        assert_eq!((app.playlist.current, app.main.state), (2, PlayState::Playing));
        assert!(app.main.elapsed > at);
        app.fades = false;
        assert!(!app.fades_to(&song), "a station is playing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn settle(app: &mut App) {
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(25));
            app.tick();
        }
    }

    fn songs(name: &str, n: usize, secs: u32) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gamp-app-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..n {
            tone(&dir.join(format!("{:02} Song {i}.wav", i + 1)), secs);
        }
        dir
    }

    #[test]
    fn gamp_opens_where_you_were() {
        let dir = songs("resume", 2, 20);
        let data = std::env::temp_dir().join(format!("gamp-resume-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let open = || {
            let mut app = App::new(OutputKind::Null, None).unwrap();
            app.data_dir = data.clone();
            app.load_session();
            settle(&mut app);
            app
        };
        let mut app = open();
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        app.play_index(1);
        settle(&mut app);
        app.seek(12.0);
        settle(&mut app);
        app.save_session();
        drop(app);

        // Opens on that track, paused at its place, the time showing.
        let mut app = open();
        assert_eq!(app.playlist.current, 1);
        assert_eq!(app.main.state, PlayState::Paused);
        assert!((app.main.elapsed - 12.0).abs() < 1.0, "{}", app.main.elapsed);
        if let Ok(dir) = std::env::var("GAMP_SNAPSHOTS") {
            app.redraw(Kind::Main);
            app.win(Kind::Main).unwrap().frame.to_image().save(format!("{dir}/reopened.png")).unwrap();
        }
        // The time stays up (no pause blink) until it plays.
        for _ in 0..3 {
            app.blink_at = Instant::now() - Duration::from_secs(2);
            app.tick();
            assert!(app.main.blink_on);
        }
        // Closed again without playing: still there.
        app.save_session();
        drop(app);
        let mut app = open();
        assert!((app.main.elapsed - 12.0).abs() < 1.0, "{}", app.main.elapsed);
        // Play goes on from there (double-clicking it in the playlist too).
        app.play_index(1);
        settle(&mut app);
        assert_eq!(app.main.state, PlayState::Playing);
        assert!(app.main.elapsed >= 12.0 && app.main.elapsed < 14.0, "{}", app.main.elapsed);

        // Stopped, then closed: where it stopped.
        app.seek(8.0);
        settle(&mut app);
        app.player.stop(); // the Stop button
        settle(&mut app);
        app.save_session();
        drop(app);
        let mut app = open();
        assert!(app.main.elapsed >= 8.0 && app.main.elapsed < 10.0, "{}", app.main.elapsed);

        // Heard to the end: the start next time.
        app.play();
        app.seek(18.0);
        settle(&mut app);
        app.save_session();
        drop(app);
        let app = open();
        assert_eq!(app.main.state, PlayState::Stopped);
        let _ = std::fs::remove_dir_all(&data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_place_survives_slow_seeks_and_tracks_that_cant_open_yet() {
        let dir = songs("resume2", 2, 20);
        let data = std::env::temp_dir().join(format!("gamp-resume2-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let fresh = || {
            let mut app = App::new(OutputKind::Null, None).unwrap();
            app.data_dir = data.clone();
            app
        };
        let saved = || serde_json::from_slice::<crate::session::Session>(&std::fs::read(data.join("session.json")).unwrap()).unwrap().position;
        let mut app = fresh();
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        app.seek(12.0);
        settle(&mut app);
        app.save_session();
        let place = saved();
        assert!(place >= 12.0 && place < 13.0, "{place}");
        drop(app);

        // Saved straight after opening, before the seek has landed: the place stays.
        let mut app = fresh();
        app.load_session();
        app.save_session();
        assert_eq!(saved(), place);
        settle(&mut app);
        drop(app);

        // The track can't open when Gamp starts (a stream just after waking):
        // nothing skips ahead or plays, and the place is kept...
        let song = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).min().unwrap();
        let good = std::fs::read(&song).unwrap();
        std::fs::write(&song, b"not audio yet").unwrap();
        let mut app = fresh();
        app.load_session();
        settle(&mut app);
        assert_eq!(app.playlist.current, 0);
        assert_ne!(app.main.state, PlayState::Playing);
        app.save_session();
        assert_eq!(saved(), place);
        // ...and Play, once it can, goes on from there.
        std::fs::write(&song, good).unwrap();
        app.play();
        settle(&mut app);
        assert_eq!(app.main.state, PlayState::Playing);
        assert!(app.main.elapsed >= place && app.main.elapsed < place + 2.0, "{}", app.main.elapsed);

        // A seek on its way: the time and the bar show where it's going, and that's the place.
        app.seek_wait = Some((15.0, Instant::now()));
        app.tick();
        assert_eq!(app.main.seeking, Some(0.75));
        assert_eq!(app.heard.as_ref().unwrap().3, 15.0);
        // Another track picked meanwhile: the seek doesn't follow it.
        app.play_index(0);
        app.tick();
        assert!(app.seek_wait.is_none());
        assert_eq!(app.main.seeking, None);
        // Stop lets go of a place Gamp reopened at.
        app.resume = Some((0, PathBuf::new(), None, 5.0));
        app.reopened = true;
        app.stop();
        settle(&mut app);
        assert!(app.resume.is_none() && !app.reopened);
        assert_eq!(app.main.state, PlayState::Stopped);
        let _ = std::fs::remove_dir_all(&data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_command_line_and_assistants_drive_the_player() {
        let dir = songs("remote", 2, 2);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = std::env::temp_dir().join(format!("gamp-remote-{}", std::process::id()));
        let files = serde_json::json!({ "items": [dir.to_string_lossy()] });
        app.remote("open", &files, false).unwrap();
        assert_eq!(app.playlist.entries.len(), 2);
        app.remote("play", &serde_json::json!({ "n": 2 }), false).unwrap();
        assert_eq!(app.playlist.current, 1);
        assert!(app.remote("play", &serde_json::json!({ "n": 3 }), false).is_err());
        let v = app.remote("volume", &serde_json::json!({ "level": 25 }), false).unwrap();
        assert_eq!(v["volume"], 25.0);
        // A web address joins the end, and its address is never shown.
        app.remote("add", &serde_json::json!({ "items": ["https://example.com/stream"] }), false).unwrap();
        let q = app.remote("queue", &serde_json::json!({}), false).unwrap();
        assert_eq!(q["rows"].as_array().unwrap().len(), 3);
        assert!(q["rows"][2].get("file").is_none() && !q.to_string().contains("/media/"), "{q}");
        app.remote("add", &serde_json::json!({ "items": ["https://ann:secret@example.com/live?token=abc"] }), false).unwrap();
        let q = app.remote("queue", &serde_json::json!({}), false).unwrap();
        assert_eq!(q["rows"][3]["title"], "example.com");
        assert!(!q.to_string().contains("secret") && !q.to_string().contains("abc"), "{q}");
        app.playlist.entries.pop();
        // Playing already: Play leaves it playing.
        settle(&mut app);
        for _ in 0..2 {
            app.remote("play", &serde_json::json!({}), false).unwrap();
            settle(&mut app);
            assert_eq!(app.player.status().state, State::Playing);
        }
        let there = std::env::current_exe().unwrap();
        let gone = |items: serde_json::Value| crate::remote::missing("open", &serde_json::json!({ "items": items }));
        assert_eq!(gone(serde_json::json!([there, "https://x/a.mp3", "/no/such/file.mp3"])).as_deref(), Some("/no/such/file.mp3"));
        assert_eq!(gone(serde_json::json!([there, "https://x/a.mp3"])), None);
        assert_eq!(app.remote("skin", &serde_json::json!({ "name": "classic" }), false).unwrap()["skin"], "GAMP Classic");
        // Several files opened together come from a Gamp each, one after another.
        for (i, n) in [1, 2, 1].into_iter().enumerate() {
            if i == 2 {
                app.batch = Instant::now().checked_sub(Duration::from_secs(5));
            }
            app.remote("open", &serde_json::json!({ "items": [dir.join(format!("{:02} Song {}.wav", i % 2 + 1, i % 2)).to_string_lossy()], "batch": true }), false).unwrap();
            assert_eq!(app.playlist.entries.len(), n, "file {i}");
        }
        app.remote("open", &files, false).unwrap();
        app.remote("add", &serde_json::json!({ "items": ["https://example.com/stream"] }), false).unwrap();
        // Assistants wait for the person to let them in.
        assert!(app.remote("status", &serde_json::json!({}), true).unwrap_err().contains("Let AI assistants"));
        app.menu_action("mcp", None);
        assert_eq!(app.remote("status", &serde_json::json!({}), true).unwrap()["rows"], 3);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&app.data_dir);
    }

    #[test]
    fn dialog_answers_do_their_job() {
        let dir = songs("dialogs", 2, 2);
        let data = std::env::temp_dir().join(format!("gamp-dialogs-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = data.clone();
        let answer = |ask, paths: Vec<PathBuf>| crate::dialog::Answer { ask, paths, yes: false };
        // Open files: they're in the playlist.
        app.answered(answer(Ask::OpenFolder { replace: true }, vec![dir.clone()]));
        assert_eq!(app.playlist.entries.len(), 2);
        // Save playlist: the file is written, with .m3u8 added.
        app.answered(answer(Ask::SavePlaylist, vec![data.join("Mine")]));
        let saved = std::fs::read_to_string(data.join("Mine.m3u8")).unwrap();
        assert!(saved.starts_with("#EXTM3U") && saved.contains("Song 1"));
        // Cancelled: nothing happens.
        app.answered(answer(Ask::OpenFiles { replace: true }, vec![]));
        assert_eq!(app.playlist.entries.len(), 2);
        let _ = std::fs::remove_dir_all(&data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// GAMP Modern is for new ones: whoever had GAMP Classic keeps it.
    #[test]
    fn an_update_keeps_the_look() {
        let data = std::env::temp_dir().join(format!("gamp-look-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let open = || {
            let mut app = App::new(OutputKind::Null, None).unwrap();
            app.data_dir = data.clone();
            app.load_session();
            let look = app.remote("skins", &serde_json::json!({}), false).unwrap()["current"].as_str().unwrap().to_owned();
            assert_eq!(app.skin.widgets == Skin::default_skin().widgets, look == "GAMP Classic");
            (app, look)
        };
        assert_eq!(open().1, "GAMP Modern");
        std::fs::write(data.join("session.json"), r#"{"volume":0.5}"#).unwrap();
        let (mut app, look) = open();
        assert_eq!(look, "GAMP Classic");
        for (pick, name) in [("skin:modern", "GAMP Modern"), ("skin:default", "GAMP Classic"), ("skin:modern", "GAMP Modern")] {
            app.menu_action(pick, None);
            app.save_session();
            assert_eq!(open().1, name);
        }
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Files on a drive that takes its time (here a pipe nothing writes to yet)
    /// don't hold up the window; what's opened meanwhile keeps its order.
    #[cfg(unix)]
    #[test]
    fn slow_files_dont_hold_up_the_window() {
        let dir = songs("slow", 2, 5);
        let slow = dir.join("slow");
        std::fs::create_dir_all(&slow).unwrap();
        let pipe = slow.join("00 Pipe.mp3");
        let answer = |after: u64| {
            assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
            let pipe = pipe.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(after));
                let end = std::fs::OpenOptions::new().write(true).open(&pipe);
                std::fs::remove_file(&pipe).unwrap();
                drop(end);
            })
        };
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_wait = Duration::from_millis(50);
        let answered = answer(1500);
        let begun = Instant::now();
        assert!(app.open_files(vec![slow.clone()], true));
        assert!(begun.elapsed() < Duration::from_millis(1000), "the window waited {:?}", begun.elapsed());
        // Added while the first are still being read: they come after them.
        app.open_files(vec![dir.join("02 Song 1.wav")], false);
        app.put_entries(vec![Entry::remote("/media/x".into(), "Link".into(), String::new(), None, false)], false);
        app.tick();
        assert!(app.playlist.entries.is_empty() && app.busy());
        assert_eq!(app.main.message.as_deref(), Some(LOADING));
        answered.join().unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !app.opening.is_empty() && Instant::now() < until {
            app.tick();
            std::thread::sleep(Duration::from_millis(10));
        }
        let rows: Vec<String> = app.playlist.entries.iter().map(|e| e.title.clone()).collect();
        assert_eq!((rows.len(), rows[0].as_str(), rows[2].as_str()), (3, "00 Pipe", "Link"), "{rows:?}");
        assert_ne!(app.main.message.as_deref(), Some(LOADING));

        // Something else opened in its place, or the list cleared: it isn't waited for.
        let answered = answer(300);
        app.open_files(vec![slow.clone()], true);
        app.open_wait = Duration::from_secs(10);
        app.open_files(vec![dir.join("02 Song 1.wav")], true);
        answered.join().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        app.tick();
        assert_eq!(app.playlist.entries.len(), 1);
        assert_ne!(app.playlist.entries[0].title, "00 Pipe");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A list somebody put together is never gone for good by one click.
    #[test]
    fn a_playlist_comes_back() {
        let dir = songs("undo", 4, 5);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        let titles = |a: &App| a.playlist.entries.iter().map(|e| e.title.clone()).collect::<Vec<_>>();
        let undo = |a: &mut App| {
            a.modifiers = ModifiersState::CONTROL;
            a.key(Kind::Playlist, &Key::Character("z".into()), None);
            a.modifiers = ModifiersState::empty();
        };
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        let all = titles(&app);
        assert_eq!(all.len(), 4);
        app.play_index(2);
        settle(&mut app);
        // Cleared.
        app.pl_menu_action(PlMenu::Remove, 1, None);
        assert!(app.playlist.entries.is_empty() && app.main.message.as_deref().unwrap().contains("+Z"));
        undo(&mut app);
        assert_eq!((titles(&app), app.playlist.current), (all.clone(), 2));
        // Another file in its place, from the Finder or the library.
        app.open_files(vec![dir.join("01 Song 0.wav")], true);
        settle(&mut app);
        assert_eq!(app.playlist.entries.len(), 1);
        undo(&mut app);
        assert_eq!((titles(&app), app.playlist.current), (all.clone(), 0), "what plays goes on");
        assert_eq!(app.main.state, PlayState::Playing);
        // A dozen single songs later it is still one step away.
        for i in 0..12 {
            app.open_files(vec![dir.join(format!("0{} Song {}.wav", i % 4 + 1, i % 4))], true);
        }
        undo(&mut app);
        assert_eq!(titles(&app), all);
        // CROP with nothing picked changes nothing; REM and the sorting come back.
        app.pl.selected.clear();
        app.pl_menu_action(PlMenu::Remove, 2, None);
        assert_eq!(titles(&app), all);
        app.pl.selected = BTreeSet::from([1, 2]);
        app.remove_selected();
        assert_eq!(app.playlist.entries.len(), 2);
        undo(&mut app);
        assert_eq!(titles(&app), all);
        // And the way back goes further than one step; then there's nothing left to undo.
        for _ in 0..12 {
            undo(&mut app);
        }
        assert!(!app.playlist.entries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Japanese, Chinese and Korean are composed: shown as they come, taken when done.
    #[test]
    fn composed_words_reach_the_fields() {
        use winit::event::Ime;
        let mut app = App::new(OutputKind::Null, None).unwrap();
        // Nowhere to type: nothing happens, and the letters stay commands.
        app.ime(Kind::Library, Ime::Commit("あ".into()));
        app.ime_tick();
        assert!(!app.win(Kind::Library).is_some_and(|w| w.ime));
        app.lib_open(crate::library::Page::Settings, true);
        app.lib_focus(Some("folder_path".into()));
        app.key(Kind::Library, &Key::Character("/".into()), Some("/"));
        for so_far in ["o", "おn", "おん", "音"] {
            app.ime(Kind::Library, Ime::Preedit(so_far.into(), None));
        }
        let f = &app.lib.fields["folder_path"];
        assert_eq!((f.value.as_str(), f.composing.as_str()), ("/", "音"));
        app.ime(Kind::Library, Ime::Preedit(String::new(), None));
        app.ime(Kind::Library, Ime::Commit("音楽".into()));
        app.key(Kind::Library, &Key::Character("1".into()), Some("1"));
        let f = &app.lib.fields["folder_path"];
        assert_eq!((f.value.as_str(), f.composing.as_str(), f.caret), ("/音楽1", "", 4));
        app.redraw(Kind::Library);
        // Jump to file filters by it.
        app.playlist.set(vec![Entry::remote("/a".into(), "坂本龍一".into(), String::new(), None, false), Entry::remote("/b".into(), "Other".into(), String::new(), None, false)]);
        app.jump_show(true);
        app.ime(Kind::Jump, Ime::Commit("坂本".into()));
        assert_eq!(app.jump.view.rows.len(), 1);
        // A password is typed key by key.
        app.lib_focus(Some("srv_pass".into()));
        assert!(app.typing_in(Kind::Library).unwrap().password);
    }

    #[test]
    fn connecting_counts_its_dots() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.main.message = Some(CONNECTING.into());
        let mut seen = Vec::new();
        for _ in 0..5 {
            app.marquee_at = Instant::now() - MARQUEE_STEP;
            app.tick();
            seen.push(app.main.message.clone().unwrap());
        }
        assert_eq!(seen, ["CONNECTING.", "CONNECTING..", "CONNECTING...", "CONNECTING", "CONNECTING."]);
    }

    #[test]
    fn a_problem_report_carries_the_error_and_version() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        assert!(app.main_menu_has("Report a problem…"));
        app.say("CAN'T PLAY: no stream for this track & that");
        assert!(app.main_menu_has("Report a problem… (CAN'T PLAY: no stream for th)"));
        let url = app.report_url();
        assert!(url.starts_with("https://github.com/gworkshopapps/g-amp/issues/new?labels=bug&title=CAN%27T%20PLAY"));
        assert!(url.contains(&format!("Gamp%20{}%20on%20", env!("CARGO_PKG_VERSION"))));
        assert!(url.contains("%26%20that") && !url.contains(' '));
    }

    #[test]
    fn g_drop_finds_presets_by_name() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = std::env::temp_dir().join(format!("gamp-find-{}", std::process::id()));
        let press = |app: &mut App, k: NamedKey| app.key(Kind::Vis, &Key::Named(k), None);
        let name = |app: &App| app.drop.engine.preset_name();
        app.redraw(Kind::Vis);
        // A click on the bar opens the whole list, by name.
        app.cursor_moved(Kind::Vis, 60.0, 28.0, None);
        app.press(Kind::Vis, None);
        assert!(app.drop.finding);
        assert_eq!(app.drop.matches.len(), gamp_vis::PRESETS.len());
        // Letters are typed, not commands (H is random, R cycles, space is next).
        let first = name(&app);
        for c in "rain ne".chars() {
            app.key(Kind::Vis, &Key::Character(c.to_string().into()), Some(&c.to_string()));
        }
        assert_eq!(name(&app), first);
        let found: Vec<_> = app.drop.matches.iter().map(|&i| gamp_vis::PRESETS[i].name).collect();
        assert_eq!(found, ["Neon Rain", "Rain Tunnel"]);
        // Down tries the next at once; it stays, and Enter closes the list.
        press(&mut app, NamedKey::ArrowDown);
        assert_eq!(name(&app), found[1]);
        assert!(!app.drop.engine.auto);
        press(&mut app, NamedKey::Enter);
        assert_eq!((name(&app), app.drop.finding), (found[1], false));
        // Clicking a row shows it, and the wheel scrolls the list, not the volume.
        app.key(Kind::Vis, &Key::Character("/".into()), Some("/"));
        app.redraw(Kind::Vis);
        let (volume, top) = (app.main.volume, app.drop.top);
        app.cursor_moved(Kind::Vis, 60.0, 60.0, None);
        app.wheel(Kind::Vis, if top > 0 { 1.0 } else { -1.0 });
        assert_ne!(app.drop.top, top);
        assert_eq!(app.main.volume, volume);
        app.redraw(Kind::Vis);
        app.press(Kind::Vis, None);
        assert_eq!(name(&app), gamp_vis::PRESETS[app.drop.matches[app.drop.row.unwrap()]].name);
        // Nothing found: Enter changes nothing. No search in full screen.
        app.key(Kind::Vis, &Key::Character("q".into()), Some("qqq"));
        let now = name(&app);
        press(&mut app, NamedKey::Enter);
        assert_eq!(name(&app), now);
        app.drop_find(true);
        app.drop_fullscreen(true);
        assert!(!app.drop.finding);
        let _ = std::fs::remove_dir_all(&app.data_dir);
    }

    #[test]
    fn g_drop_keeps_its_preset_through_command_keys() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.drop_cycle(false);
        app.drop.engine.select(31, true);
        app.modifiers = ModifiersState::SUPER;
        for c in ["h", "r", "f"] {
            app.key(Kind::Vis, &Key::Character(c.into()), Some(c));
        }
        assert_eq!(app.drop.engine.current(), 31);
        assert!(!app.drop.engine.auto);
        assert!(!app.drop.fullscreen);
        // Alone, H still picks one at random.
        app.modifiers = ModifiersState::empty();
        app.key(Kind::Vis, &Key::Character("h".into()), Some("h"));
        assert_ne!(app.drop.engine.current(), 31);
    }

    #[test]
    fn main_window_buttons_drive_the_player() {
        let dir = songs("main", 3, 4);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        assert_eq!(app.playlist.entries.len(), 3);
        assert_eq!(app.main.state, PlayState::Playing);
        assert!(app.main.title.starts_with("1. 01 Song 0"), "{}", app.main.title);
        assert_eq!(app.main.khz, Some(22));
        assert_eq!(app.main.stereo, Some(false));
        click(&mut app, Kind::Main, 70, 95); // pause
        settle(&mut app);
        assert_eq!(app.main.state, PlayState::Paused);
        click(&mut app, Kind::Main, 45, 95); // play
        settle(&mut app);
        assert_eq!(app.main.state, PlayState::Playing);
        // Play again pauses where it is, not back to the start.
        let was = app.main.elapsed;
        click(&mut app, Kind::Main, 45, 95);
        settle(&mut app);
        assert_eq!(app.main.state, PlayState::Paused);
        assert!(app.main.elapsed >= was, "{} < {was}", app.main.elapsed);
        click(&mut app, Kind::Main, 45, 95);
        settle(&mut app);
        assert_eq!(app.main.state, PlayState::Playing);
        click(&mut app, Kind::Main, 112, 95); // next
        settle(&mut app);
        assert_eq!(app.playlist.current, 1);
        click(&mut app, Kind::Main, 20, 95); // previous
        settle(&mut app);
        assert_eq!(app.playlist.current, 0);
        // Volume slider dragged to the left is silence.
        app.redraw(Kind::Main);
        at(&mut app, Kind::Main, 110, 63);
        app.press(Kind::Main, None);
        at(&mut app, Kind::Main, 100, 63);
        app.main_drag(100);
        assert_eq!(app.player.volume(), 0.0);
        app.release(Kind::Main, None);
        // Seek to the middle (it plays on while settling; slow CI runners go further).
        click(&mut app, Kind::Main, 16 + 14 + 110, 76);
        settle(&mut app);
        assert!(app.main.elapsed > 1.6 && app.main.elapsed < 3.0, "{}", app.main.elapsed);
        // Shuffle, repeat, stop, close.
        click(&mut app, Kind::Main, 180, 95);
        click(&mut app, Kind::Main, 220, 95);
        assert!(app.main.shuffle && app.main.repeat);
        click(&mut app, Kind::Main, 90, 95);
        settle(&mut app);
        assert_eq!(app.main.state, PlayState::Stopped);
        // EQ and PL buttons hide and show their windows.
        click(&mut app, Kind::Main, 225, 62);
        assert!(!app.main.eq_open && !app.wins[&Kind::Eq].visible);
        click(&mut app, Kind::Main, 225, 62);
        assert!(app.main.eq_open);
        click(&mut app, Kind::Main, 267, 6);
        assert!(app.quit);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gdrop_clicks_move_edges_resize_and_cycling_is_kept() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = std::env::temp_dir().join(format!("gamp-drop-{}", std::process::id()));
        app.redraw(Kind::Vis);
        let first = app.drop.engine.current();
        // A click on the picture doesn't switch presets.
        app.cursor_moved(Kind::Vis, 100.0, 100.0, None);
        app.press(Kind::Vis, None);
        app.release(Kind::Vis, None);
        assert_eq!(app.drop.engine.current(), first);
        // The left edge, dragged 50 px out: wider, the right edge stays put.
        app.wins.get_mut(&Kind::Vis).unwrap().move_to(500, 300);
        let (w0, h0) = (app.drop.width, app.drop.height);
        app.cursor_moved(Kind::Vis, 2.0, 100.0, None);
        app.press(Kind::Vis, None);
        app.cursor_moved(Kind::Vis, -48.0, 100.0, None);
        app.release(Kind::Vis, None);
        assert_eq!((app.drop.width, app.drop.height), (w0 + 50, h0));
        assert_eq!(app.win(Kind::Vis).unwrap().pos.0, 450);
        // Stay on one preset, and still after a restart.
        assert!(app.drop.engine.auto);
        app.menu_action("drop:preset:5", None);
        assert_eq!(app.drop.engine.current(), 5);
        assert!(app.save_due.is_some_and(|t| t <= Instant::now()), "it's saved at the next tick");
        assert!(!app.drop.engine.auto);
        app.save_session();
        let mut again = App::new(OutputKind::Null, None).unwrap();
        again.data_dir = app.data_dir.clone();
        again.load_session();
        assert!(!again.drop.engine.auto);
        assert_eq!(again.drop.engine.current(), 5);
        let _ = std::fs::remove_dir_all(&app.data_dir);
    }

    #[test]
    fn a_changed_shortcut_works_shows_in_the_menu_and_is_kept() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = std::env::temp_dir().join(format!("gamp-keys-{}", std::process::id()));
        // Settings › Keyboard shortcuts: Shuffle gets R, which Repeat has.
        app.menu_action("keys:open", None);
        app.lib_form_action("keys:set:play:shuffle");
        app.key(Kind::Library, &Key::Character("r".into()), Some("r"));
        assert!(app.key_clash.is_some());
        app.lib_form_action("keys:steal");
        assert_eq!((app.keys.key("play:shuffle"), app.keys.key("play:repeat")), ("R".to_owned(), String::new()));
        let shuffle = app.main.shuffle;
        app.key(Kind::Main, &Key::Character("r".into()), Some("r"));
        assert_eq!((app.main.shuffle, app.main.repeat), (!shuffle, false));
        // Option's letters on a Mac: the key without modifiers is what counts.
        let open = app.main.playlist_open;
        app.modifiers = ModifiersState::ALT;
        app.bare_key = Some(Key::Character("e".into()));
        app.key(Kind::Main, &Key::Dead(Some('´')), None);
        app.modifiers = ModifiersState::empty();
        assert_eq!(app.main.playlist_open, !open);
        let mut menu = app.main_menu();
        app.key_hints(&mut menu);
        fn find(items: &[Item], id: &str) -> Option<String> {
            items.iter().find_map(|i| match i {
                Item::Action { id: x, shortcut, .. } if x == id => Some(shortcut.clone()),
                Item::Submenu { items, .. } => find(items, id),
                _ => None,
            })
        }
        assert_eq!(find(&menu, "play:shuffle").as_deref(), Some("R"));
        assert_eq!(find(&menu, "play:repeat").as_deref(), Some(""));
        app.save_session();
        let mut again = App::new(OutputKind::Null, None).unwrap();
        again.data_dir = app.data_dir.clone();
        again.load_session();
        assert_eq!(again.keys.key("play:shuffle"), "R");
        let _ = std::fs::remove_dir_all(&app.data_dir);
    }

    #[test]
    fn the_size_setting_scales_every_window_and_is_kept() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = std::env::temp_dir().join(format!("gamp-size-{}", std::process::id()));
        // ⌘+ twice, ⌘− once, ⌘0: 120%, 110%, back to 100%.
        app.modifiers = ModifiersState::SUPER;
        app.key(Kind::Library, &Key::Character("=".into()), Some("="));
        app.key(Kind::Main, &Key::Character("+".into()), Some("+"));
        assert_eq!(app.size, 1.2);
        app.key(Kind::Main, &Key::Character("-".into()), Some("-"));
        assert_eq!(app.size, 1.1);
        app.key(Kind::Eq, &Key::Character("0".into()), Some("0"));
        assert_eq!(app.size, 1.0);
        app.modifiers = ModifiersState::empty();
        let lib = app.logical_size(Kind::Library);
        app.menu_action("size:1.5", None);
        assert_eq!(app.logical_size(Kind::Main), LogicalSize::new(413, 174));
        assert_eq!(app.logical_size(Kind::Library).width, (lib.width as f64 * 1.5).round() as u32);
        app.save_session();
        let mut again = App::new(OutputKind::Null, None).unwrap();
        again.data_dir = app.data_dir.clone();
        again.load_session();
        assert_eq!(again.size, 1.5);
        // A session from before sizes: double size becomes 200%.
        std::fs::write(app.data_dir.join("session.json"), r#"{"double": true}"#).unwrap();
        again.load_session();
        assert_eq!(again.size, 2.0);
        let _ = std::fs::remove_dir_all(&app.data_dir);
    }

    #[test]
    fn sleep_timer_fades_out_then_stops_and_stop_after_skips_the_queue() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.set_volume(0.8, false);
        // Ten seconds left of a 30-second fade: a third of the volume.
        app.sleep_at = Some((Instant::now() + Duration::from_secs(10), SLEEP_FADE));
        app.tick();
        assert!((app.player.volume() - 0.8 / 3.0).abs() < 0.02, "{}", app.player.volume());
        // Time's up: stopped, the volume back for next time, timer gone.
        app.sleep_at = Some((Instant::now(), SLEEP_FADE));
        app.tick();
        assert_eq!(app.player.status().state, State::Stopped);
        assert_eq!(app.player.volume(), 0.8);
        assert!(app.sleep_at.is_none());
        app.menu_action("sleep:30", None);
        assert!(app.sleep_label().contains("30 min left"));
        app.menu_action("sleep:0", None);
        assert!(app.sleep_at.is_none());
        // Stop after current: nothing gets queued behind the track.
        app.playlist.set(vec![Entry::remote("/a".into(), "A".into(), String::new(), None, false), Entry::remote("/b".into(), "B".into(), String::new(), None, false)]);
        app.menu_action("opt:stopafter", None);
        let before = app.ids.len();
        app.queue_after(0);
        assert_eq!(app.ids.len(), before);
        app.menu_action("opt:stopafter", None);
        assert!(!app.stop_after);
    }

    #[test]
    fn a_change_is_saved_a_second_later_also_when_nothing_plays() {
        let data = std::env::temp_dir().join(format!("gamp-soon-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = data.clone();
        app.stirred = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        app.remote("volume", &serde_json::json!({ "level": 33 }), false).unwrap();
        app.changed();
        assert!(app.busy(), "it stays awake to save");
        app.save_tick();
        assert!(!data.join("session.json").exists());
        std::thread::sleep(Duration::from_millis(1050));
        app.save_tick();
        let s: crate::session::Session = serde_json::from_slice(&std::fs::read(data.join("session.json")).unwrap()).unwrap();
        assert!((s.volume - 0.33).abs() < 0.01, "{}", s.volume);
        assert!(app.save_due.is_none());
        std::fs::remove_dir_all(&data).ok();
    }

    #[test]
    fn a_cue_sheet_plays_as_tracks_of_one_file() {
        let dir = std::env::temp_dir().join(format!("gamp-cue-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        tone(&dir.join("album.wav"), 3);
        std::fs::write(dir.join("album.cue"), "PERFORMER \"Band\"\nFILE \"album.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    INDEX 01 00:01:00\n  TRACK 03 AUDIO\n    TITLE \"Three\"\n    INDEX 01 00:02:00\n").unwrap();
        // The folder shows the sheet's tracks, not the whole file again.
        assert_eq!(playlist::expand(std::slice::from_ref(&dir)), vec![dir.join("album.cue")]);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.join("album.cue")], true);
        let titles: Vec<String> = app.playlist.entries.iter().map(|e| e.display()).collect();
        assert_eq!(titles, ["Band - One", "Band - Two", "Band - Three"]);
        assert_eq!(app.playlist.entries[1].duration, Some(1.0));
        assert!(app.m3u().contains("#EXTGAMP-PART:1.000,2.000"));
        // It plays on from one into the next, each row's time from its own start.
        let mut seen = vec![];
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline && app.main.state != PlayState::Stopped || seen.is_empty() {
            app.tick();
            if app.main.state == PlayState::Playing {
                assert!(app.main.elapsed < 1.3, "row {} at {}", app.playlist.current, app.main.elapsed);
                if seen.last() != Some(&app.playlist.current) {
                    seen.push(app.playlist.current);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(seen, [0, 1, 2]);
        // A row picked by hand starts at its place in the file.
        app.play_index(1);
        settle(&mut app);
        let s = app.player.status();
        assert!(s.position >= 1.0 && s.position < 1.9, "{}", s.position);
        // "Stop after current track" means this one, though the file goes on.
        app.play_index(0);
        app.stop_after = true;
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline && app.stop_after {
            app.tick();
            std::thread::sleep(Duration::from_millis(20));
        }
        settle(&mut app);
        assert_eq!((app.playlist.current, app.main.state), (0, PlayState::Stopped));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// GAMP_TEST_BOOK=<folder with book.m4b and Audiobooks/book.mp3, three 30 s chapters>.
    #[test]
    #[ignore]
    fn an_audiobook_opens_in_chapters_and_plays_faster() {
        let dir = PathBuf::from(std::env::var("GAMP_TEST_BOOK").unwrap());
        for f in ["book.m4b", "Audiobooks/book.mp3"] {
            let rows = crate::longform::entries(&dir.join(f));
            let titles: Vec<&str> = rows.iter().map(|e| e.title.as_str()).collect();
            assert_eq!(titles, ["Opening", "The Middle", "The End"], "{f}");
            assert!(rows.iter().all(|e| e.spoken), "{f}");
            assert!((rows[1].start - 30.0).abs() < 0.1 && rows[1].duration.is_some_and(|d| (d - 30.0).abs() < 0.2), "{f}: {:?}", rows[1]);
        }
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.join("book.m4b")], true);
        app.play_index(0);
        settle(&mut app);
        // Book seconds heard in two seconds, at 1x and then at 2x.
        let heard = |app: &mut App| {
            let (a, t) = (app.player.status().position, Instant::now());
            while t.elapsed() < Duration::from_secs(2) {
                app.tick();
                std::thread::sleep(Duration::from_millis(20));
            }
            app.player.status().position - a
        };
        let normal = heard(&mut app);
        app.menu_action("speed:2", None);
        settle(&mut app);
        let fast = heard(&mut app);
        assert!((1.6..2.4).contains(&(fast / normal)), "{normal} then {fast}");
        // On into the next chapter, its time from its own start.
        app.seek(28.0);
        let t = Instant::now();
        while app.playlist.current == 0 && t.elapsed() < Duration::from_secs(30) {
            app.tick();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(app.playlist.current, 1);
        assert!(app.main.elapsed < 2.0, "{}", app.main.elapsed);
    }

    /// A link that leads nowhere must not make the next list that comes in
    /// replace the playlist.
    #[test]
    fn a_link_that_fails_leaves_the_playlist_alone() {
        let dir = songs("deadlink", 2, 1);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        let page = |title: &str| crate::library::Page::Search { sid: title.into(), title: title.into() };
        let list = || gamp_core::sources::Listing { items: vec![gamp_core::sources::Item { url: Some("/media/local/1".into()), ..gamp_core::sources::Item::track("1", "Other") }], ..Default::default() };
        app.lib_open(page("soundcloud"), true);
        app.lib.view.search.value = "https://soundcloud.com/gone/gone".into();
        app.lib_submit("search");
        assert!(app.pending_stream);
        let key = app.lib.page.key();
        // An older list, then the link's own answer: gone. Then another list.
        app.lib_reply(crate::backend::Reply::Listing { key: "local\u{1f}tracks".into(), result: Ok(list()) });
        app.lib_reply(crate::backend::Reply::Listing { key: format!("{key}\u{1f}#1"), result: Err("gone".into()) });
        app.lib_reply(crate::backend::Reply::Listing { key: "local\u{1f}tracks".into(), result: Ok(list()) });
        assert_eq!(app.playlist.entries.len(), 2, "the playlist was replaced");
        assert!(app.playlist.entries.iter().all(|e| e.url.is_none()));
        // The link's own answer does play; one to a search before it doesn't.
        app.lib.view.search.value = "https://soundcloud.com/there/song".into();
        app.lib_submit("search");
        app.lib_reply(crate::backend::Reply::Listing { key: format!("{key}\u{1f}#1"), result: Ok(list()) });
        assert_eq!(app.playlist.entries.len(), 2);
        app.lib_reply(crate::backend::Reply::Listing { key: format!("{key}\u{1f}#2"), result: Ok(list()) });
        assert_eq!(app.playlist.entries.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The song picked stays picked when the list is sorted, and a big list sorts at once.
    #[test]
    fn sorting_keeps_the_pick_and_is_quick() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.lib_open(crate::library::Page::List { sid: "local".into(), node: "tracks".into(), title: "Audio".into() }, true);
        let n = 20_000;
        let items = (0..n).map(|i| gamp_core::sources::Item::track(format!("{i}"), format!("Song {:05}", n - i))).collect();
        app.lib.cache.insert(app.lib.page.key(), gamp_core::sources::Listing { items, ..Default::default() });
        app.lib_show();
        app.lib.view.table.selected = std::collections::BTreeSet::from([3]);
        let title = app.lib.view.table.columns.iter().position(|c| c.0 == "Title").unwrap();
        let t = Instant::now();
        app.lib_click_header(title);
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        let picked: Vec<_> = app.lib.view.table.selected.iter().map(|i| app.lib.items[*i].id.clone()).collect();
        assert_eq!(picked, ["3"]);
        assert_eq!(app.lib.items[0].title, "Song 00001");
    }

    /// Tab goes through the fields that show: a hidden one would swallow the password.
    #[test]
    fn tab_stays_in_the_fields_that_show() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.lib_open(crate::library::Page::Settings, true);
        app.lib_focus(Some("srv_url".into()));
        let mut seen = vec![];
        for _ in 0..200 {
            app.lib_key(&Key::Named(NamedKey::Tab), None);
            seen.extend(app.lib.focus.clone());
        }
        let form = format!("{:?}", app.lib.view.form);
        assert!(seen.iter().all(|id| form.contains(&format!("Field({id:?}"))), "{seen:?}");
        assert!(seen.contains(&"srv_url".to_string()));
    }

    /// Stopped and left alone, Gamp sleeps; an update on its way or a stream
    /// being connected must not wait for the mouse.
    #[test]
    fn work_under_way_keeps_gamp_awake() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.stirred = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        app.main.message = None;
        assert!(!app.busy());
        app.update_coming = true;
        assert!(app.busy());
        app.update_coming = false;
        app.main.message = Some(tm(CONNECTING).into());
        assert!(app.busy());
    }

    /// One file name in an old encoding, and a session file that is damaged.
    #[cfg(unix)]
    #[test]
    fn the_session_survives_odd_names_and_damage() {
        use std::os::unix::ffi::OsStrExt;
        let data = std::env::temp_dir().join(format!("gamp-oddname-{}", std::process::id()));
        std::fs::create_dir_all(&data).unwrap();
        let odd = PathBuf::from(std::ffi::OsStr::from_bytes(b"/m/caf\xe9.mp3"));
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = data.clone();
        app.playlist.set(vec![Entry { path: odd.clone(), title: "Cafe".into(), ..Default::default() }]);
        assert!(app.remote("queue", &serde_json::json!({}), false).is_ok());
        app.save_session();
        let mut again = App::new(OutputKind::Null, None).unwrap();
        again.data_dir = data.clone();
        assert!(again.load_session().is_some());
        assert_eq!(again.playlist.entries[0].path, odd);
        // Damaged: Gamp starts afresh, and the old file stays beside it.
        std::fs::write(data.join("session.json"), b"{\"volume\": 0.5, \"tracks\": [").unwrap();
        assert!(again.load_session().is_none());
        again.save_session();
        assert!(std::fs::read(data.join("session.json.bad")).unwrap().ends_with(b"["));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn soundcloud_lists_show_and_sort_by_date_plays_and_likes() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.lib_open(crate::library::Page::Search { sid: "soundcloud".into(), title: "SoundCloud › Search".into() }, true);
        let mk = |t: &str, d: &str, p: u64, l: u64| gamp_core::sources::Item { url: Some("/x".into()), date: d.into(), plays: Some(p), likes: Some(l), artist_link: "https://soundcloud.com/porter-robinson".into(), ..gamp_core::sources::Item::track("web:1", t).by("Porter Robinson") };
        let items = vec![mk("Old hit", "2012-04-10", 12_345_678, 900), mk("New", "2026-09-18", 4321, 245_000), mk("Middle", "2024-07-25", 101_838, 2714)];
        app.lib.cache.insert(app.lib.page.key(), gamp_core::sources::Listing { items, ..Default::default() });
        app.lib_show();
        let t = &app.lib.view.table;
        let heads: Vec<&str> = t.columns.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(heads, ["Artist", "Title", "Posted", "Plays", "Likes", "Length"]);
        assert_eq!(t.rows[0].cells[2..5], ["2012-04-10", "12M", "900"]);
        let titles = |a: &App| a.lib.items.iter().map(|i| i.title.clone()).collect::<Vec<_>>();
        // A header click: newest / most first; again: the other way.
        for (col, first) in [(2, "New"), (3, "Old hit"), (4, "New")] {
            app.lib_click_header(col);
            assert_eq!(titles(&app)[0], first, "column {col}");
        }
        app.lib_click_header(4);
        assert_eq!(titles(&app)[0], "Old hit");
        // Right-click a track: the uploader's latest.
        app.lib.view.table.selected = std::collections::BTreeSet::from([0]);
        app.lib_artist();
        assert_eq!(app.lib.view.search.value, "https://soundcloud.com/porter-robinson");
        assert!(!app.pending_stream);
    }

    /// Just after a row is picked, the engine still names the track before it:
    /// that must not move the list back, or a damaged row is followed by the
    /// one after the old track.
    #[test]
    fn what_played_before_does_not_move_the_list_back() {
        let dir = songs("old-news", 3, 3);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        app.play_index(0);
        settle(&mut app);
        let before = app.player.status();
        assert_eq!(app.heard_part(&before).map(|p| p.0), Some(0));
        app.play_index(2);
        assert!(app.heard_part(&before).is_none());
        settle(&mut app);
        assert_eq!(app.heard_part(&app.player.status()).map(|p| p.0), Some(2));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_playlist_scrolls_to_the_track_that_plays() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        let songs: Vec<gamp_core::sources::Item> = (0..99).map(|i| gamp_core::sources::Item { url: Some(format!("/media/test-tone.wav?{i}")), ..gamp_core::sources::Item::track(i.to_string(), "Song") }).collect();
        app.lib_send(songs, true);
        app.playlist.current = 54;
        app.load_current(false);
        assert!(app.pl.top <= 54 && 54 < app.pl.top + app.pl.visible_rows());
    }

    /// End to end against the live stats server, one step per run:
    /// `GAMP_E2E=share|dont|off|on|problem|forget WINAMP_DATA=<empty dir> cargo test -p gamp e2e_stats -- --ignored --nocapture`
    /// (the server's table is checked between steps).
    #[test]
    #[ignore]
    fn e2e_stats() {
        use crate::dialog::{Answer, Ask};
        let step = std::env::var("GAMP_E2E").unwrap();
        // Never the real data folder: the steps save, and "forget" deletes it.
        assert!(std::env::var_os("WINAMP_DATA").is_some(), "set WINAMP_DATA to an empty folder");
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = data_dir();
        app.load_session();
        let say = |a: &Ask, yes| Answer { ask: a.clone(), paths: Vec::new(), yes };
        match step.as_str() {
            // First start, answered Got it / Turn off (stats_start's dialog, answered).
            "share" | "dont" => app.answered(say(&Ask::Stats, step == "share")),
            "off" | "on" => app.menu_action("stats", None),
            // A problem with a path and an address in it.
            "problem" => app.say_f("CAN'T PLAY: {}", &[&"/Users/x/Song.mp3 192.168.1.5"]),
            "forget" => {
                std::thread::sleep(Duration::from_secs(1));
                app.answered(say(&Ask::Forget, true)); // exits
            }
            _ => panic!("unknown step"),
        }
        std::thread::sleep(Duration::from_secs(4));
        app.save_session();
        println!("E2E {step}: told={} off={}", app.stats_told, app.stats_off);
    }

    #[test]
    fn reports_need_a_yes_to_the_right_words() {
        assert_eq!(reports(false, false, false), Reports::Ask);
        assert_eq!(reports(false, false, true), Reports::Ask);
        // Answered OK or Cancel on Windows: asked again.
        assert_eq!(reports(true, false, false), Reports::Ask);
        assert_eq!(reports(true, true, false), Reports::Ask);
        assert_eq!(reports(true, false, true), Reports::On);
        assert_eq!(reports(true, true, true), Reports::Off);
        // Turned off without ever being asked (settings written by hand).
        assert_eq!(reports(false, true, false), Reports::Off);
    }

    #[test]
    fn donate_can_be_hidden_and_stays_under_options() {
        fn count(items: &[Item]) -> usize {
            items.iter().map(|i| match i {
                Item::Action { id, .. } => (id == "donate") as usize,
                Item::Submenu { items, .. } => count(items),
                _ => 0,
            }).sum()
        }
        let mut app = App::new(OutputKind::Null, None).unwrap();
        assert_eq!(count(&app.main_menu()), 2);
        app.menu_action("donate:hide", None);
        assert_eq!(count(&app.main_menu()), 1);
    }

    #[test]
    fn a_long_menu_goes_on_in_more() {
        let items: Vec<Item> = (0..40).map(|i| Item::action(format!("x{i}"), "Preset")).collect();
        let fit = super::fit_menu(items, 300);
        assert!(menu::size(&fit).1 <= 300);
        assert!(matches!(fit.last(), Some(Item::Submenu { .. })));
        fn count(items: &[Item]) -> usize {
            items.iter().map(|i| if let Item::Submenu { items, .. } = i { count(items) } else { 1 }).sum()
        }
        assert_eq!(count(&fit), 40);
    }

    #[test]
    fn a_loose_file_favorited_from_the_playlist_plays_again() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        let path = std::env::temp_dir().join(format!("gamp-fav-{}.mp3", std::process::id()));
        std::fs::write(&path, b"").unwrap();
        let fav = gamp_core::sources::Item::track(format!("file\u{1f}{}", path.display()), "Song");
        app.lib_send(vec![fav], true);
        assert_eq!(app.playlist.entries[0].path, path);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_favorited_part_of_a_file_plays_only_that_part() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        let fav = gamp_core::sources::Item::track("part\u{1f}61.5\u{1f}120\u{1f}/music/album.flac", "Second song").by("Band");
        let last = gamp_core::sources::Item::track("part\u{1f}120\u{1f}\u{1f}/music/album.flac", "Last song");
        app.lib_send(vec![fav, last], true);
        let e = &app.playlist.entries;
        assert_eq!((e[0].path.to_str(), e[0].start, e[0].end, e[0].duration), (Some("/music/album.flac"), 61.5, Some(120.0), Some(58.5)));
        assert_eq!((e[0].title.as_str(), e[0].artist.as_str()), ("Second song", "Band"));
        assert_eq!((e[1].start, e[1].end), (120.0, None));
    }

    #[test]
    fn saved_playlists_keep_spotify_songs() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = std::env::temp_dir().join(format!("gamp-lists-{}", std::process::id()));
        // Add to an empty playlist: there, but not playing.
        let song = gamp_core::sources::Item { url: Some("/media/spotify/4DIL3Xgnb9PAqewEf9FRZa.wav".into()), title: "Spineless".into(), artist: "Stick To Your Guns".into(), duration: Some(204.0), ..gamp_core::sources::Item::track("4DIL3Xgnb9PAqewEf9FRZa", "Spineless") };
        app.lib_send(vec![song], true);
        assert_eq!(app.playlist.entries.len(), 1);
        assert_eq!(app.player.status().state, State::Stopped);
        // Saved where LOAD LIST finds it, then loaded back.
        let dir = app.data_dir.join("playlists");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Road trip.m3u8"), app.m3u()).unwrap();
        let lists = app.saved_playlists();
        assert_eq!(lists.len(), 1);
        app.clear_playlist();
        app.menu_action(&format!("list:{}", lists[0].display()), None);
        let e = &app.playlist.entries[0];
        assert_eq!((e.url.as_deref(), e.artist.as_str(), e.title.as_str()), (Some("/media/spotify/4DIL3Xgnb9PAqewEf9FRZa.wav"), "Stick To Your Guns", "Spineless"));
        // A SoundCloud preview says so, with the length it really plays.
        let preview = gamp_core::sources::Item { url: Some("/media/soundcloud/web%3A1.mp3".into()), duration: Some(320.0), info: "SoundCloud only allows a 30-second preview of this track".into(), ..gamp_core::sources::Item::track("web:1", "One More Time") };
        app.lib_send(vec![preview], true);
        let e = app.playlist.entries.last().unwrap();
        assert_eq!((e.title.as_str(), e.duration), ("One More Time (preview)", Some(30.0)));
        let _ = std::fs::remove_dir_all(&app.data_dir);
    }

    #[test]
    fn equalizer_sliders_and_presets() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.redraw(Kind::Eq);
        // Drag the 1 kHz band (x 150) to the top: +12 dB.
        at(&mut app, Kind::Eq, 155, 43);
        app.press(Kind::Eq, None);
        app.release(Kind::Eq, None);
        assert_eq!(app.eq.bands[4], 12.0);
        assert_eq!(app.player.eq().bands[4], 12.0);
        // ON turns it off.
        click(&mut app, Kind::Eq, 20, 22);
        assert!(!app.eq.on && !app.player.eq().on);
        app.menu_action("preset:Rock", None);
        assert_eq!(app.eq.bands, eq_window::PRESETS.iter().find(|p| p.0 == "Rock").unwrap().1);
        app.menu_action("preset:flat", None);
        assert_eq!(app.eq.bands, [0.0; 10]);
        // A dropped .q1 library: every preset joins the menu, the first is used.
        app.data_dir = std::env::temp_dir().join(format!("gamp-eqf-{}", std::process::id()));
        let rock = eqf::Preset { name: "My Rock".into(), preamp: 3.0, bands: eq_window::PRESETS[12].1 };
        let mut lib = eqf::write(&rock);
        lib.extend_from_slice(&eqf::write(&eqf::Preset { name: "A/B".into(), ..rock.clone() })[31..]);
        let file = app.data_dir.join("lib.q1");
        std::fs::create_dir_all(&app.data_dir).unwrap();
        std::fs::write(&file, lib).unwrap();
        app.open_files(vec![file], true);
        assert!((app.eq.preamp - 3.0).abs() < 0.3 && (app.eq.bands[0] - rock.bands[0]).abs() < 0.3);
        let Item::Submenu { items, .. } = &app.preset_menu()[0] else { panic!() };
        let names: Vec<&str> = items.iter().filter_map(|i| if let Item::Action { label, .. } = i { Some(label.as_str()) } else { None }).collect();
        assert!(names.contains(&"My Rock") && names.contains(&"A-B"), "{names:?}");
        let _ = std::fs::remove_dir_all(&app.data_dir);
    }

    #[test]
    fn playlist_selection_menus_and_reordering() {
        let dir = songs("pl", 5, 2);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        app.redraw(Kind::Playlist);
        let row = |i: i32| 23 + plw::ROW * i + 4;
        // Click row 3, shift-click row 1: rows 1..3 selected.
        click(&mut app, Kind::Playlist, 60, row(3));
        app.modifiers = ModifiersState::SHIFT;
        click(&mut app, Kind::Playlist, 60, row(1));
        app.modifiers = ModifiersState::empty();
        assert_eq!(app.pl.selected, BTreeSet::from([1, 2, 3]));
        assert!(app.pl.running.starts_with("0:06/0:10"), "{}", app.pl.running);
        // REM › SEL removes them.
        app.pl_menu_action(PlMenu::Remove, 3, None);
        assert_eq!(app.playlist.entries.len(), 2);
        assert_eq!(app.playlist.entries[1].title, "05 Song 4");
        // MISC › Sort list opens the sort menu; Reverse acts on it.
        app.pl_menu_action(PlMenu::Misc, 0, None);
        assert_eq!(app.menus.len(), 1);
        assert_eq!(app.menus[0].items.len(), 5);
        app.menu_action("sort:reverse", None);
        assert_eq!(app.playlist.entries[0].title, "05 Song 4");
        assert_eq!(app.playlist.current, 1, "the playing track keeps its place in the queue");
        app.menu_action("sort:title", None);
        assert_eq!(app.playlist.entries[1].title, "05 Song 4");
        assert_eq!(app.playlist.current, 0);
        // MISC › Misc opts: the HTML page lands in the data folder; tags re-read.
        app.pl_menu_action(PlMenu::Misc, 2, None);
        assert_eq!(app.menus[0].items.len(), 2);
        app.menu_action("misc:html", None);
        let page = std::fs::read_to_string(gamp_core::store::data_dir().join("playlist.html")).unwrap();
        assert!(page.contains("2 tracks in playlist"), "{page}");
        app.playlist.entries[1].title = "wrong".into();
        app.menu_action("misc:reread", None);
        assert_eq!(app.playlist.entries[1].title, "05 Song 4");
        assert_eq!(app.main.message.as_deref(), Some("READ INFO ON 2 FILES"));
        // A plain click on SEL is its bottom item, SEL ALL (ADD is add files).
        let (w, h) = app.pl.size();
        let sel_x = PlMenu::Select.x(w as i32) + 5;
        app.close_menus(); // the Misc opts pop-up is still open
        click(&mut app, Kind::Playlist, sel_x, h as i32 - 20);
        assert_eq!(app.pl.selected.len(), 2);
        assert!(app.pl.menu.is_none());
        // Double-click a row plays it.
        app.pl.selected.clear();
        click(&mut app, Kind::Playlist, 60, row(1));
        click(&mut app, Kind::Playlist, 60, row(1));
        settle(&mut app);
        assert_eq!(app.playlist.current, 1);
        // Reorder: select the first and move it down one.
        app.pl.selected = BTreeSet::from([0]);
        app.move_selection(1);
        assert_eq!(app.playlist.entries[0].title, "05 Song 4");
        assert_eq!(app.playlist.current, 0, "the playing track keeps its place in the queue");
        // Resizing snaps to 25×29 steps.
        assert_eq!(plw::snap_size(275 + 30, 145 + 10), (300, 145));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_playlists_keep_links() {
        let dir = songs("m3u", 2, 2);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        app.playlist.append(vec![
            Entry::remote("/media/local/9?s=ab".into(), "Title".into(), "Art".into(), Some(200.0), false),
            Entry::remote("/media/remote/radio/x?s=cd".into(), "SomaFM".into(), String::new(), None, true),
        ]);
        let text = app.m3u();
        assert!(text.contains("http://127.0.0.1:8742/media/local/9?s=ab"), "{text}");
        let list = dir.join("saved.m3u8");
        std::fs::write(&list, &text).unwrap();
        // A plain station address, as another program would write it.
        std::fs::write(&list, text + "#EXTINF:-1,Groove Salad\nhttp://ice.somafm.com/groovesalad\n").unwrap();
        app.open_files(vec![list], true);
        settle(&mut app);
        let e = &app.playlist.entries;
        assert_eq!(e.len(), 5, "{e:?}");
        assert_eq!(e[0].title, "01 Song 0");
        assert_eq!((e[2].url.as_deref(), e[2].artist.as_str(), e[2].title.as_str(), e[2].duration, e[2].live), (Some("/media/local/9?s=ab"), "Art", "Title", Some(200.0), false));
        assert_eq!((e[3].url.as_deref(), e[3].title.as_str(), e[3].live), (Some("/media/remote/radio/x?s=cd"), "SomaFM", true));
        assert!(e[4].url.as_deref().unwrap().starts_with("/media/remote/radio/http"), "{:?}", e[4].url);
        assert_eq!((e[4].title.as_str(), e[4].live), ("Groove Salad", true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn jump_to_file_finds_and_plays() {
        let dir = songs("jump", 5, 2);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        let typed = |app: &mut App, t: &str| {
            for c in t.chars() {
                app.key(Kind::Jump, &Key::Character(c.to_string().into()), Some(&c.to_string()));
            }
        };
        // J opens it listing everything, the playing track picked.
        app.key(Kind::Main, &Key::Character("j".into()), Some("j"));
        assert!(app.jump.open);
        assert_eq!(app.jump.matches.len(), 5);
        assert_eq!(app.jump.view.selected, Some(0));
        assert!(app.jump.view.rows[0].current);
        // Words match anywhere, in any case.
        typed(&mut app, "SONG 4");
        assert_eq!(app.jump.matches, vec![3, 4], "'4' is in '04 Song 3' too");
        typed(&mut app, " 05");
        assert_eq!(app.jump.matches, vec![4]);
        assert_eq!(app.jump.view.status, "1 of 5");
        app.key(Kind::Jump, &Key::Named(NamedKey::Enter), None);
        settle(&mut app);
        assert_eq!(app.playlist.current, 4);
        assert!(!app.jump.open, "Enter plays and closes");
        // No match: Enter does nothing; Escape closes.
        app.jump_toggle();
        typed(&mut app, "zzz");
        assert!(app.jump.matches.is_empty() && app.jump.view.selected.is_none());
        app.key(Kind::Jump, &Key::Named(NamedKey::Enter), None);
        assert!(app.jump.open);
        app.key(Kind::Jump, &Key::Named(NamedKey::Backspace), None);
        app.key(Kind::Jump, &Key::Named(NamedKey::Backspace), None);
        app.key(Kind::Jump, &Key::Named(NamedKey::Backspace), None);
        assert_eq!(app.jump.matches.len(), 5);
        assert_eq!(app.jump.view.selected, Some(4), "the playing track is picked");
        app.key(Kind::Jump, &Key::Named(NamedKey::ArrowDown), None);
        assert_eq!(app.jump.view.selected, Some(4), "clamped at the end");
        app.key(Kind::Jump, &Key::Named(NamedKey::ArrowUp), None);
        app.key(Kind::Jump, &Key::Named(NamedKey::ArrowUp), None);
        assert_eq!(app.jump.view.selected, Some(2));
        app.key(Kind::Jump, &Key::Named(NamedKey::Escape), None);
        assert!(!app.jump.open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_info_shows_and_saves_tags() {
        let dir = songs("info", 2, 3);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        settle(&mut app);
        app.pl.selected = BTreeSet::from([1]);
        app.pl_menu_action(PlMenu::Misc, 1, None);
        assert!(app.info.open);
        assert_eq!(app.info.view.heading, "2. 02 Song 1.wav");
        let get = |app: &App, l: &str| app.info.view.rows.iter().find(|(k, _)| k == l).map(|(_, v)| v.clone()).unwrap_or_default();
        assert!(get(&app, "Format").contains("WAV") && get(&app, "Format").contains("22.05 kHz") && get(&app, "Format").contains("mono"), "{:?}", app.info.view.rows);
        assert_eq!(get(&app, "Length"), "0:03");
        assert!(app.info.view.place.ends_with("02 Song 1.wav"));
        // The Title field has focus; type a title, Tab to Artist, Enter saves.
        assert_eq!(app.info.focus, Some(0));
        let typed = |app: &mut App, t: &str| {
            for c in t.chars() {
                app.key(Kind::Info, &Key::Character(c.to_string().into()), Some(&c.to_string()));
            }
        };
        typed(&mut app, "Nightcall");
        app.key(Kind::Info, &Key::Named(NamedKey::Tab), None);
        typed(&mut app, "Kavinsky");
        app.key(Kind::Info, &Key::Named(NamedKey::Tab), None);
        app.key(Kind::Info, &Key::Named(NamedKey::Tab), None);
        typed(&mut app, "2010");
        app.key(Kind::Info, &Key::Named(NamedKey::Tab), None);
        typed(&mut app, "3/12");
        app.key(Kind::Info, &Key::Named(NamedKey::Enter), None);
        assert_eq!(app.info.view.status, "Saved");
        assert!(app.info.open, "stays open after saving");
        assert_eq!(app.playlist.entries[1].display(), "Kavinsky - Nightcall");
        assert_eq!(app.pl.tracks[1].title, "Kavinsky - Nightcall");
        // Reopening reads the saved tags back from the file.
        app.key(Kind::Info, &Key::Named(NamedKey::Escape), None);
        assert!(!app.info.open);
        app.modifiers = ModifiersState::ALT;
        app.key(Kind::Playlist, &Key::Character("3".into()), None);
        app.modifiers = ModifiersState::empty();
        let values: Vec<&str> = app.info.view.fields.iter().map(|(_, f)| f.value.as_str()).collect();
        assert_eq!(values, ["Nightcall", "Kavinsky", "", "2010", "3/12", "", ""]);
        // A network track is read-only.
        app.playlist.append(vec![Entry::remote("/media/local/9".into(), "Title".into(), "Art".into(), Some(200.0), false)]);
        app.info_show(Some(2));
        assert!(app.info.view.fields.is_empty());
        assert!(app.info.view.rows.contains(&("Artist".to_owned(), "Art".to_owned())) && app.info.view.rows.contains(&("Length".to_owned(), "3:20".to_owned())), "{:?}", app.info.view.rows);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn menus_open_and_act() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.context_menu(Kind::Main, None);
        assert_eq!(app.menus.len(), 1);
        // Hover "Options" opens its sub-menu; pick "Double size".
        let options = app.menus[0].items.iter().position(|i| matches!(i, Item::Submenu { label, .. } if label == "Options")).unwrap();
        app.redraw(Kind::Menu(0));
        let y = menu::item_top(&app.menus[0].items, options) + 4;
        app.menu_hover(0, 20, y, None);
        assert_eq!(app.menus.len(), 2);
        app.redraw(Kind::Menu(1));
        let dbl = app.menus[1].items.iter().position(|i| matches!(i, Item::Action { id, .. } if id == "opt:double")).unwrap();
        let y = menu::item_top(&app.menus[1].items, dbl) + 4;
        app.menus[1].win.cursor = (20, y);
        app.release(Kind::Menu(1), None);
        assert_eq!(app.size, 2.0);
        assert!(app.menus.is_empty());
        // A click elsewhere closes an open menu without acting.
        app.context_menu(Kind::Main, None);
        click(&mut app, Kind::Main, 45, 95);
        assert!(app.menus.is_empty());
    }

    #[test]
    fn gapless_runs_through_the_list() {
        let dir = songs("gapless", 2, 1);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        let start = Instant::now();
        let mut saw_second = false;
        // Generous: CI machines run every test at once.
        while start.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(30));
            app.tick();
            saw_second |= app.playlist.current == 1 && app.main.state == PlayState::Playing;
            if saw_second && app.main.state == PlayState::Stopped {
                break;
            }
        }
        assert!(saw_second);
        assert_eq!(app.main.state, PlayState::Stopped);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(125.0), "2:05");
        assert_eq!(clock(3725.0), "1:02:05");
    }

    #[test]
    fn windows_dock_when_opened_and_close_up_when_closed() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis] {
            app.redraw(k);
        }
        let r = |app: &App, k| app.rect(k).unwrap();
        let (m, eq) = (r(&app, Kind::Main), r(&app, Kind::Eq).h);
        // Stack: main, eq, playlist; the library and G-Drop closed.
        app.wins.get_mut(&Kind::Vis).unwrap().show(false);
        app.wins.get_mut(&Kind::Eq).unwrap().move_to(m.x, m.bottom());
        app.wins.get_mut(&Kind::Playlist).unwrap().move_to(m.x, m.bottom() + eq);
        // Closing the equalizer pulls the playlist up under the main window.
        app.toggle_window(Kind::Eq);
        assert_eq!(r(&app, Kind::Playlist).y, m.bottom());
        // Opening it again slots it back in and pushes the playlist down.
        app.toggle_window(Kind::Eq);
        assert_eq!(r(&app, Kind::Eq).y, m.bottom());
        assert_eq!(r(&app, Kind::Playlist).y, m.bottom() + eq);
        // The library, parked far away, docks to the right of the stack.
        app.wins.get_mut(&Kind::Library).unwrap().show(false);
        app.wins.get_mut(&Kind::Library).unwrap().move_to(2000, 2000);
        app.toggle_window(Kind::Library);
        assert_eq!((r(&app, Kind::Library).x, r(&app, Kind::Library).y), (m.right(), m.y));
        // G-Drop docks beside the library, even if it last sat against a stray window.
        app.wins.get_mut(&Kind::Playlist).unwrap().move_to(3000, 3000);
        let vis_w = app.win(Kind::Vis).unwrap().size_px().0;
        app.wins.get_mut(&Kind::Vis).unwrap().move_to(3000 - vis_w, 3000);
        app.toggle_window(Kind::Vis);
        assert_eq!(r(&app, Kind::Vis).x, r(&app, Kind::Library).right());
    }

    #[test]
    fn docked_windows_go_back_when_the_displays_change() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library] {
            app.redraw(k);
            app.wins.get_mut(&k).unwrap().show(true);
        }
        app.wins.get_mut(&Kind::Main).unwrap().move_to(100, 100);
        let m = app.rect(Kind::Main).unwrap();
        let eq = app.rect(Kind::Eq).unwrap().h;
        app.wins.get_mut(&Kind::Eq).unwrap().move_to(m.x, m.bottom());
        app.wins.get_mut(&Kind::Playlist).unwrap().move_to(m.x, m.bottom() + eq);
        app.wins.get_mut(&Kind::Library).unwrap().move_to(2000, 2000);
        let laptop = vec![Rect { x: 0, y: 0, w: 1512, h: 982 }];
        app.redock(laptop.clone());
        // A bigger monitor: the system pushes the equalizer away.
        app.wins.get_mut(&Kind::Eq).unwrap().move_to(900, 40);
        app.redock(vec![Rect { x: 0, y: 0, w: 2560, h: 1440 }]);
        let pos = |app: &App, k| app.win(k).unwrap().pos;
        assert_eq!(pos(&app, Kind::Eq), (m.x, m.bottom()));
        assert_eq!(pos(&app, Kind::Playlist), (m.x, m.bottom() + eq));
        // Not docked before, not moved now.
        assert_eq!(pos(&app, Kind::Library), (2000, 2000));
        // Same displays: moving a window yourself stays.
        app.docked.2 = None;
        app.redock(vec![Rect { x: 0, y: 0, w: 2560, h: 1440 }]);
        app.wins.get_mut(&Kind::Eq).unwrap().move_to(900, 40);
        app.redock(vec![Rect { x: 0, y: 0, w: 2560, h: 1440 }]);
        assert_eq!(pos(&app, Kind::Eq), (900, 40));
        // Full-screen G-Drop on its own Space: the menu bar hides, nothing moves.
        app.drop.fullscreen = true;
        app.wins.get_mut(&Kind::Eq).unwrap().move_to(901, 40);
        app.redock(vec![Rect { x: 0, y: 0, w: 2560, h: 1415 }]);
        assert_eq!(pos(&app, Kind::Eq), (901, 40));
    }

    #[test]
    fn gather_puts_scattered_windows_back_around_the_main_window() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis] {
            app.redraw(k);
            app.wins.get_mut(&k).unwrap().show(true);
        }
        for (k, p) in [(Kind::Main, (100, 100)), (Kind::Eq, (-3000, 50)), (Kind::Playlist, (4000, 4000)), (Kind::Library, (10, 900)), (Kind::Vis, (-500, -500))] {
            app.wins.get_mut(&k).unwrap().move_to(p.0, p.1);
        }
        app.gather();
        let r = |k| app.rect(k).unwrap();
        let m = r(Kind::Main);
        assert_eq!((m.x, m.y), (100, 100));
        assert_eq!((r(Kind::Eq).x, r(Kind::Eq).y), (m.x, m.bottom()));
        assert_eq!((r(Kind::Playlist).x, r(Kind::Playlist).y), (m.x, r(Kind::Eq).bottom()));
        assert_eq!((r(Kind::Library).x, r(Kind::Library).y), (m.right(), m.y));
        assert_eq!((r(Kind::Vis).x, r(Kind::Vis).y), (r(Kind::Library).right(), m.y));
    }

    #[test]
    fn only_docked_windows_move_with_the_equalizer() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        for k in [Kind::Main, Kind::Eq, Kind::Playlist] {
            app.redraw(k);
        }
        let pos = |app: &App, k| app.win(k).unwrap().pos;
        let mh = app.rect(Kind::Main).unwrap().h;
        // The equalizer floats near the top; main and playlist are stacked lower.
        app.wins.get_mut(&Kind::Main).unwrap().move_to(0, 500);
        app.wins.get_mut(&Kind::Playlist).unwrap().move_to(0, 500 + mh);
        app.wins.get_mut(&Kind::Eq).unwrap().move_to(1000, 0);
        app.toggle_window(Kind::Eq);
        assert_eq!((pos(&app, Kind::Main), pos(&app, Kind::Playlist)), ((0, 500), (0, 500 + mh)), "closing a floating equalizer moves nothing");
        // A playlist parked off to the side isn't pushed when the equalizer docks.
        app.wins.get_mut(&Kind::Playlist).unwrap().move_to(1500, 900);
        app.toggle_window(Kind::Eq);
        assert_eq!(pos(&app, Kind::Eq), (0, 500 + mh));
        assert_eq!(pos(&app, Kind::Playlist), (1500, 900));
    }

    #[test]
    fn a_message_scrolls_from_its_start_and_the_title_resumes() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.main.title = "A TITLE FAR TOO LONG TO FIT IN THE LITTLE DISPLAY".into();
        app.tick();
        app.main.scroll = 40;
        app.say("A MESSAGE THAT IS ALSO MUCH TOO LONG FOR THE DISPLAY");
        app.tick();
        assert_eq!(app.main.scroll, 0, "the message starts at its beginning");
        app.main.message = None;
        app.tick();
        assert_eq!(app.main.scroll, 40, "the title picks up where it was");
    }

    /// Plays to the end; the titles in the order they were heard.
    fn play_out(app: &mut App) -> Vec<String> {
        let (start, mut heard) = (Instant::now(), Vec::<String>::new());
        while start.elapsed() < Duration::from_secs(120) {
            std::thread::sleep(Duration::from_millis(20));
            app.tick();
            if app.main.state == PlayState::Playing {
                let t = app.playlist.current().map(|e| e.title.clone()).unwrap_or_default();
                if heard.last() != Some(&t) {
                    heard.push(t);
                }
            } else if !heard.is_empty() && app.main.state == PlayState::Stopped {
                return heard;
            }
        }
        let st = app.player.status();
        panic!("still playing: {heard:?} {:?} {:?} at {}", st.state, st.track, st.position);
    }

    /// Four songs, the first one playing; `change` the list, then hear it out.
    fn changed(name: &str, change: impl FnOnce(&mut App)) -> Vec<String> {
        let dir = songs(name, 4, 1);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        // Heard, with the next one lined up behind it.
        let start = Instant::now();
        while app.main.state != PlayState::Playing || app.main.duration.is_none() {
            assert!(start.elapsed() < Duration::from_secs(30), "never started");
            std::thread::sleep(Duration::from_millis(10));
            app.tick();
        }
        assert_eq!(app.playlist.current, 0);
        change(&mut app);
        let heard = play_out(&mut app);
        let _ = std::fs::remove_dir_all(&dir);
        heard
    }

    #[test]
    fn removing_the_next_song_goes_on_with_the_one_after() {
        assert_eq!(changed("rm-next", |a| a.keep_only(BTreeSet::from([0, 2, 3]))), ["01 Song 0", "03 Song 2", "04 Song 3"]);
    }

    #[test]
    fn removing_a_later_song_keeps_the_rest_playing() {
        assert_eq!(changed("rm-later", |a| a.keep_only(BTreeSet::from([0, 1, 2]))), ["01 Song 0", "02 Song 1", "03 Song 2"]);
    }

    #[test]
    fn removing_the_playing_song_goes_on_with_what_followed_it() {
        assert_eq!(changed("rm-playing", |a| a.keep_only(BTreeSet::from([2, 3]))), ["03 Song 2", "04 Song 3"]);
    }

    #[test]
    fn reordering_later_songs_plays_them_in_the_new_order() {
        let swap = |a: &mut App| {
            a.playlist.entries.swap(2, 3);
            a.reordered();
        };
        assert_eq!(changed("swap", swap), ["01 Song 0", "02 Song 1", "04 Song 3", "03 Song 2"]);
    }

    #[test]
    fn missing_and_broken_files_are_skipped_and_stay_in_the_list() {
        let dir = songs("skip", 4, 1);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], false);
        std::fs::remove_file(dir.join("02 Song 1.wav")).unwrap();
        std::fs::write(dir.join("03 Song 2.wav"), b"not audio at all").unwrap();
        app.play_index(0);
        assert_eq!(play_out(&mut app), ["01 Song 0", "04 Song 3"]);
        assert_eq!(app.playlist.entries.len(), 4);
        // Saved and opened again: the missing one (a drive not connected) is kept.
        app.data_dir = dir.join("data");
        std::fs::create_dir_all(&app.data_dir).unwrap();
        app.save_session();
        let mut again = App::new(OutputKind::Null, None).unwrap();
        again.data_dir = app.data_dir.clone();
        again.load_session();
        assert_eq!(again.playlist.entries.len(), 4);
        assert_eq!(again.playlist.current, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn ticks(app: &mut App, secs: f64) {
        let start = Instant::now();
        while start.elapsed().as_secs_f64() < secs {
            std::thread::sleep(Duration::from_millis(5));
            app.tick();
        }
    }

    #[test]
    fn a_file_and_a_link_opened_together_both_stay() {
        let dir = songs("mixed", 2, 1);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        let (a, b) = (dir.join("01 Song 0.wav"), dir.join("02 Song 1.wav"));
        app.open_files(vec![a], true);
        app.remote("open", &serde_json::json!({ "items": [b, "http://127.0.0.1:1/x.mp3"] }), false).unwrap();
        assert_eq!(app.playlist.entries.iter().map(|e| e.url.is_some()).collect::<Vec<_>>(), [false, true]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn next_passes_over_a_missing_song() {
        let dir = songs("next-missing", 4, 5);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        std::fs::remove_file(dir.join("02 Song 1.wav")).unwrap();
        ticks(&mut app, 0.5);
        app.step(true);
        ticks(&mut app, 0.5);
        assert_eq!(app.playlist.current, 2);
        app.step(false);
        ticks(&mut app, 0.5);
        assert_eq!(app.playlist.current, 0);
        // Nothing left to go to: what plays goes on.
        for f in ["03 Song 2.wav", "04 Song 3.wav"] {
            std::fs::remove_file(dir.join(f)).unwrap();
        }
        app.step(true);
        assert_eq!((app.playlist.current, app.player.status().state), (0, State::Playing));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_song_before_a_missing_one_does_not_end_the_list() {
        let dir = songs("broken-missing", 4, 1);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], false);
        app.stop();
        std::fs::write(dir.join("01 Song 0.wav"), b"not audio at all").unwrap();
        std::fs::remove_file(dir.join("02 Song 1.wav")).unwrap();
        app.play_index(0);
        assert_eq!(play_out(&mut app), ["03 Song 2", "04 Song 3"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn repeat_gives_up_when_no_song_can_play() {
        let dir = songs("all-broken", 3, 1);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        app.stop();
        for e in &app.playlist.entries {
            std::fs::write(&e.path, b"not audio at all").unwrap();
        }
        app.set_repeat(true);
        app.play_index(0);
        ticks(&mut app, 1.0);
        let tried = app.loaded;
        ticks(&mut app, 0.5);
        assert_eq!(app.loaded, tried, "still trying");
        // Mended: it plays when asked again.
        tone(&dir.join("02 Song 1.wav"), 2);
        app.play_index(0);
        ticks(&mut app, 0.5);
        assert_eq!((app.playlist.current, app.main.state), (1, PlayState::Playing));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_extended_info_keeps_an_albums_tracks_apart() {
        let dir = songs("reread-cue", 1, 10);
        std::fs::write(dir.join("a.cue"), "FILE \"01 Song 0.wav\" WAVE\n TRACK 01 AUDIO\n  TITLE \"One\"\n  INDEX 01 00:00:00\n TRACK 02 AUDIO\n  TITLE \"Two\"\n  INDEX 01 00:04:00\n").unwrap();
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        let was: Vec<_> = app.playlist.entries.iter().map(|e| (e.title.clone(), e.start, e.end)).collect();
        assert_eq!(was.len(), 2);
        app.reread_selected();
        assert_eq!(app.playlist.entries.iter().map(|e| (e.title.clone(), e.start, e.end)).collect::<Vec<_>>(), was);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn playlists_and_songs_opened_together_all_come() {
        let dir = songs("lists", 3, 1);
        std::fs::write(dir.join("a.m3u"), "01 Song 0.wav\n").unwrap();
        std::fs::write(dir.join("b.m3u"), "02 Song 1.wav\n").unwrap();
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.join("a.m3u"), dir.join("b.m3u"), dir.join("03 Song 2.wav")], true);
        assert_eq!(app.playlist.entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["01 Song 0", "02 Song 1", "03 Song 2"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_title_on_two_lines_saves_as_one() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.playlist.set(vec![Entry::remote("/media/x/1.mp3".into(), "Two\r\nlines".into(), String::new(), Some(5.0), false)]);
        assert_eq!(app.m3u().lines().count(), 3, "{}", app.m3u());
    }

    fn wait_for(app: &mut App, what: &str, secs: u64, f: impl Fn(&App) -> bool) {
        let t = Instant::now();
        while !f(app) {
            assert!(t.elapsed() < Duration::from_secs(secs), "timed out: {what}; row {} {:?} at {}", app.playlist.current, app.main.state, app.main.elapsed);
            std::thread::sleep(Duration::from_millis(10));
            app.tick();
        }
    }

    /// One 60 s file as three tracks of 20 s.
    fn cue_album(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gamp-rows-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        tone(&dir.join("album.wav"), 60);
        std::fs::write(dir.join("album.cue"), "FILE \"album.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"One\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Two\"\n    INDEX 01 00:20:00\n  TRACK 03 AUDIO\n    TITLE \"Three\"\n    INDEX 01 00:40:00\n").unwrap();
        dir
    }

    #[test]
    fn shuffle_turned_on_while_playing_still_plays_every_song() {
        let mut short = Vec::new();
        for n in 0..6 {
            let heard = changed(&format!("rows-shuf{n}"), |a| a.set_shuffle(true));
            if heard.len() != 4 {
                short.push(heard);
            }
        }
        assert!(short.is_empty(), "lists of 4 that ended early: {short:?}");
    }

    #[test]
    fn repeat_turned_on_during_the_last_song_repeats() {
        let dir = songs("rows-repeat", 2, 3);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        app.play_index(1);
        wait_for(&mut app, "last song", 10, |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.5);
        assert_eq!(app.playlist.current, 1);
        app.set_repeat(true);
        let t = Instant::now();
        while app.playlist.current == 1 && app.main.state == PlayState::Playing && t.elapsed() < Duration::from_secs(30) {
            ticks(&mut app, 0.05);
        }
        ticks(&mut app, 0.5);
        assert_eq!((app.playlist.current, app.main.state), (0, PlayState::Playing), "Repeat is on");
    }

    #[test]
    fn repeat_turned_off_during_the_last_song_ends_there() {
        let dir = songs("rows-repeat-off", 2, 3);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.set_repeat(true);
        app.open_files(vec![dir.clone()], true);
        app.play_index(1);
        wait_for(&mut app, "last song", 10, |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.5);
        assert_eq!(app.playlist.current, 1);
        app.set_repeat(false);
        let t = Instant::now();
        while app.playlist.current == 1 && app.main.state == PlayState::Playing && t.elapsed() < Duration::from_secs(30) {
            ticks(&mut app, 0.05);
        }
        assert_eq!((app.main.state, app.playlist.current), (PlayState::Stopped, 1), "Repeat is off, and it went round");
    }

    #[test]
    fn stop_then_play_stays_on_the_cue_track() {
        let dir = cue_album("stopplay");
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.join("album.cue")], true);
        app.play_index(2);
        wait_for(&mut app, "track 3", 10, |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.3 && a.main.elapsed < 5.0);
        app.stop();
        ticks(&mut app, 0.5);
        app.play();
        ticks(&mut app, 0.7);
        let s = app.player.status();
        assert!(s.position >= 40.0, "row {} is shown, and the file plays at {:.1} s (time shown: {:.1})", app.playlist.current + 1, s.position, app.main.elapsed);
    }

    #[test]
    fn a_cue_track_reopens_where_it_was() {
        let dir = cue_album("reopen");
        let data = dir.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = data.clone();
        app.open_files(vec![dir.join("album.cue")], true);
        app.play_index(1);
        wait_for(&mut app, "track 2", 10, |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.3 && a.main.elapsed < 3.0);
        app.seek(8.0);
        wait_for(&mut app, "the seek", 10, |a| a.main.elapsed > 8.2 && a.main.elapsed < 12.0);
        app.save_session();
        let s: crate::session::Session = serde_json::from_slice(&std::fs::read(data.join("session.json")).unwrap()).unwrap();
        assert!(s.position > 27.0, "8 s into a 20 s track (28 s in the file): the place saved is {}", s.position);
    }

    #[test]
    fn picking_a_cue_track_from_far_into_another_song_plays_it() {
        let dir = cue_album("jump");
        let long = dir.join("long.wav");
        tone(&long, 100);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![long, dir.join("album.cue")], true);
        assert_eq!(app.playlist.entries.len(), 4);
        // Shuffled as 1, 2, 4, 3 can come out: One isn't followed by Two.
        app.playlist.entries.swap(2, 3);
        app.reordered();
        wait_for(&mut app, "the long one", 10, |a| a.main.state == PlayState::Playing && a.main.duration.is_some());
        app.seek(90.0);
        wait_for(&mut app, "the seek", 10, |a| a.main.elapsed > 90.1);
        app.play_index(1);
        app.tick(); // the same pass of the event loop
        let after = app.playlist.current;
        ticks(&mut app, 0.6);
        assert_eq!((after, app.playlist.current), (1, 1), "row 2 was picked");
    }

    #[test]
    fn removing_the_playing_song_before_a_cue_track_lets_it_play_out() {
        let dir = cue_album("remove");
        let long = dir.join("long.wav");
        tone(&long, 100);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![long, dir.join("album.cue")], true);
        app.playlist.entries.swap(2, 3);
        app.reordered();
        wait_for(&mut app, "the long one", 10, |a| a.main.state == PlayState::Playing && a.main.duration.is_some());
        app.seek(90.0);
        wait_for(&mut app, "the seek", 10, |a| a.main.elapsed > 90.1);
        let id = app.player.status().track;
        app.keep_only(BTreeSet::from([1, 2, 3]));
        ticks(&mut app, 0.5);
        assert_eq!(app.player.status().track, id, "the removed song plays to its end; now row {}", app.playlist.current);
    }

    #[test]
    fn removing_the_playing_song_does_not_give_its_place_to_the_next() {
        let dir = songs("rows-heard", 3, 30);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = dir.join("data");
        app.open_files(vec![dir.clone()], true);
        wait_for(&mut app, "playing", 10, |a| a.main.state == PlayState::Playing && a.main.duration.is_some());
        app.seek(20.0);
        wait_for(&mut app, "the seek", 10, |a| a.main.elapsed > 20.1);
        app.keep_only(BTreeSet::from([1, 2]));
        ticks(&mut app, 0.3);
        app.save_session();
        let s: crate::session::Session = serde_json::from_slice(&std::fs::read(app.data_dir.join("session.json")).unwrap()).unwrap();
        assert_eq!((s.current, s.position), (0, 0.0), "song 2 was never heard");
    }

    #[test]
    fn next_after_removing_the_playing_song_goes_to_the_next_song() {
        let dir = songs("rows-rmnext", 4, 20);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], true);
        wait_for(&mut app, "playing", 10, |a| a.main.state == PlayState::Playing && a.main.duration.is_some());
        app.keep_only(BTreeSet::from([1, 2, 3]));
        ticks(&mut app, 0.2);
        app.step(true);
        assert_eq!(app.playlist.current().unwrap().title, "02 Song 1");
    }

    #[test]
    fn adding_songs_while_nothing_plays_stays_silent() {
        let dir = songs("rows-add", 3, 5);
        // As after a start with a saved list and no place in it.
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.playlist.set(vec![Entry::read(&dir.join("01 Song 0.wav")), Entry::read(&dir.join("02 Song 1.wav"))]);
        app.sync_playlist();
        ticks(&mut app, 0.2);
        assert_eq!(app.main.state, PlayState::Stopped);
        app.open_files(vec![dir.join("03 Song 2.wav")], false);
        ticks(&mut app, 0.7);
        assert_eq!(app.main.state, PlayState::Stopped, "adding a song started row {}", app.playlist.current + 1);
    }

    #[test]
    fn stop_after_off_while_stopped_stays_silent() {
        let dir = songs("rows-stopafter", 3, 5);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.playlist.set((0..3).map(|i| Entry::read(&dir.join(format!("0{} Song {i}.wav", i + 1)))).collect());
        app.sync_playlist();
        app.toggle_stop_after();
        app.toggle_stop_after();
        ticks(&mut app, 0.7);
        assert_eq!(app.main.state, PlayState::Stopped, "Ctrl+V twice started row {}", app.playlist.current + 1);
    }

    #[test]
    fn a_song_listed_twice_keeps_its_row_when_others_move() {
        let dir = songs("rows-twice", 3, 5);
        let e = |i: usize| Entry::read(&dir.join(format!("0{} Song {i}.wav", i + 1)));
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.playlist.set(vec![e(0), e(1), e(0), e(2), e(1)]);
        app.playlist.current = 2;
        app.pl.selected = BTreeSet::from([4]);
        app.move_selection(-1);
        assert_eq!(app.playlist.current, 2, "the second copy plays, and row 5 moved up one");
    }

    #[test]
    fn two_playlist_names_with_a_dot_stay_two_playlists() {
        let dir = std::env::temp_dir().join(format!("gamp-rows-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new(OutputKind::Null, None).unwrap();
        for n in ["Best of Vol. 1", "Best of Vol. 2"] {
            app.playlist.set(vec![Entry { path: format!("/{n}.mp3").into(), title: n.into(), ..Default::default() }]);
            app.playlist_saved(dir.join(n));
        }
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["Best of Vol. 1.m3u8", "Best of Vol. 2.m3u8"]);
    }

    #[test]
    fn a_skin_opened_from_downloads_is_there_next_time() {
        let dir = std::env::temp_dir().join(format!("gamp-rows-skin-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Downloads")).unwrap();
        let from = dir.join("Downloads/mine.wsz");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/skins/gamp-classic.wsz"), &from).unwrap();
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = dir.join("data");
        app.load_skin(Some(from.clone()));
        assert!(app.data_dir.join("skins/mine.wsz").exists());
        app.save_session();
        std::fs::remove_file(&from).unwrap();
        let mut again = App::new(OutputKind::Null, None).unwrap();
        again.data_dir = app.data_dir.clone();
        again.load_session();
        assert!(again.skin_path.is_some(), "the copy is in the skins folder, and the skin is gone");
    }

    #[cfg(unix)]
    #[test]
    fn a_kept_skin_opened_by_another_way_to_it_is_not_emptied() {
        let dir = std::env::temp_dir().join(format!("gamp-rows-skin3-{}", std::process::id()));
        let classic = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/skins/gamp-classic.wsz");
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = dir.join("data");
        std::fs::create_dir_all(app.data_dir.join("skins")).unwrap();
        std::fs::copy(classic, app.data_dir.join("skins/base.wsz")).unwrap();
        std::os::unix::fs::symlink(app.data_dir.join("skins"), dir.join("link")).unwrap();
        app.load_skin(Some(dir.join("link/base.wsz")));
        assert!(std::fs::metadata(app.data_dir.join("skins/base.wsz")).unwrap().len() > 0, "0 bytes left");
    }

    #[test]
    fn leaving_the_shortcut_page_gives_the_keys_back() {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.keys_open();
        app.lib_form_action("keys:set:help");
        assert!(app.key_capture.is_some());
        // Never mind: the library is closed.
        app.toggle_window(Kind::Library);
        app.key(Kind::Main, &Key::Character("r".into()), Some("r"));
        app.key(Kind::Main, &Key::Character("r".into()), Some("r"));
        app.key(Kind::Main, &Key::Character("r".into()), Some("r"));
        assert!(app.main.repeat, "R is Repeat; pressed three times, nothing. Still waiting for a key: {:?}", app.key_capture);
    }

    #[test]
    fn file_info_saves_to_its_own_row() {
        let dir = songs("rows-info", 3, 1);
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.open_files(vec![dir.clone()], false);
        app.info_show(Some(0));
        app.sort_playlist(playlist::Sort::Reverse);
        app.info.view.fields[0].1.value = "New name".into();
        app.info_save();
        assert_eq!(app.info.view.status, "Saved");
        let rows: Vec<_> = app.playlist.entries.iter().map(|e| (e.path.file_stem().unwrap().to_string_lossy().into_owned(), e.title.clone())).collect();
        assert_eq!(rows[0].1, "03 Song 2", "{rows:?}");
        assert_eq!(rows[2].1, "New name", "{rows:?}");
    }

    /// A file on a drive that doesn't answer, played by a pipe nobody writes to.
    #[cfg(unix)]
    #[test]
    fn a_drive_that_does_not_answer_does_not_hold_the_window() {
        let dir = songs("rows-fifo", 1, 5);
        let fifo = dir.join("02 stuck.wav");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let (tx, rx) = std::sync::mpsc::channel();
        let (a, b) = (dir.join("01 Song 0.wav"), fifo.clone());
        std::thread::spawn(move || {
            let mut app = App::new(OutputKind::Null, None).unwrap();
            app.playlist.set(vec![Entry::read(&a), Entry { path: b, title: "stuck".into(), ..Default::default() }]);
            app.play_index(0); // lines up row 2
            let _ = tx.send(());
        });
        let r = rx.recv_timeout(Duration::from_secs(5));
        // Let it go.
        let _ = std::fs::OpenOptions::new().write(true).open(&fifo);
        assert!(r.is_ok(), "Play on row 1 did not return in 5 s: the window thread waits in open() of row 2");
    }
}

#[cfg(test)]
#[path = "review_skin_tests.rs"]
mod review_skin_tests;

#[cfg(test)]
#[path = "fix_tests.rs"]
mod fix_tests;

#[cfg(all(test, unix))]
#[path = "round2_tests.rs"]
mod round2_tests;
#[cfg(test)]
#[path = "round2b_tests.rs"]
mod round2b_tests;
#[cfg(all(test, unix))]
#[path = "fix2_tests.rs"]
mod fix2_tests;
#[cfg(test)]
#[path = "round3_tests.rs"]
mod round3_tests;
#[cfg(test)]
#[path = "speed_tests.rs"]
mod speed_tests;
#[cfg(test)]
#[path = "round4_tests.rs"]
mod round4_tests;
