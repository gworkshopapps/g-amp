//! The G-Drop window: Gamp's MilkDrop-style visualizer in a generic
//! Winamp frame (or full screen), rendered at the screen's resolution.

use std::time::Instant;

use gamp_audio::analysis::Spectrum;
use gamp_ui::Frame;
use gamp_ui::menu::Item;
use gamp_ui::jump_window::{self as jw, Row};
use gamp_ui::library_window::{self as lw, Hot, gen_frame};
use gamp_vis::GDrop;
use winit::keyboard::{Key, NamedKey};
use winit::window::Fullscreen;

use crate::app::{App, Kind};

pub struct DropState {
    pub engine: GDrop,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub focused: bool,
    pub spectrum: Spectrum,
    pub wave: Vec<f32>,
    pub spec: Vec<f32>,
    pub last: Instant,
    /// Show the preset's name until then.
    pub name_until: Option<Instant>,
    pub pressed_close: bool,
    /// Average time a frame takes to make and show, in ms.
    pub cost_ms: f32,
    /// The search bar over the picture (not in full screen).
    pub find: lw::Field,
    /// Its list is open, beside the picture.
    pub finding: bool,
    /// Presets in the list (their numbers), in name order.
    pub matches: Vec<usize>,
    /// The row picked, and the first one showing.
    pub row: Option<usize>,
    pub top: usize,
    pub hots: Vec<(Hot, lw::R)>,
}

impl Default for DropState {
    fn default() -> Self {
        DropState {
            engine: GDrop::new(256, 192),
            width: 275 + 25 * 4,
            height: 232,
            fullscreen: false,
            focused: false,
            spectrum: Spectrum::new(1024),
            wave: vec![0.0; 1024],
            spec: Vec::new(),
            last: Instant::now(),
            name_until: None,
            pressed_close: false,
            cost_ms: 0.0,
            find: lw::Field::new("Search presets"),
            finding: false,
            matches: Vec::new(),
            row: None,
            top: 0,
            hots: Vec::new(),
        }
    }
}

const BAR: i32 = 16;
const LIST: i32 = 132;

/// Where the picture goes inside the frame: under the search bar, beside its list.
fn inner(w: u32, h: u32, full: bool, finding: bool) -> lw::R {
    let side = if finding { LIST + 1 } else { 0 };
    if full { (0, 0, w as i32, h as i32) } else { (11 + side, 21 + BAR, w as i32 - 19 - side, h as i32 - 35 - BAR) }
}

/// Where the search bar's list goes.
fn list(w: u32, h: u32) -> lw::R {
    let (_, y, _, height) = inner(w, h, false, false);
    (11, y, LIST, height)
}

impl App {
    pub fn drop_visible(&self) -> bool {
        self.wins.get(&Kind::Vis).is_some_and(|w| w.visible)
    }

    /// Animates only while music plays and it can be seen; stopped or
    /// paused it holds its last frame, as Winamp's visualizers did.
    pub fn drop_animating(&self) -> bool {
        self.main.state == gamp_ui::main_window::PlayState::Playing && self.wins.get(&Kind::Vis).is_some_and(|w| w.visible && !w.occluded)
    }

    /// Draws a frame of the visualizer into the window.
    /// 60 frames a second when the machine keeps up easily, else 30.
    pub fn drop_tick(&self) -> std::time::Duration {
        if self.drop.cost_ms > 7.0 { crate::app::TICK } else { crate::app::VIS_TICK }
    }

    /// The preset's name goes after its time, also when nothing moves.
    pub fn drop_tick_name(&mut self) {
        if self.drop.name_until.is_some_and(|t| Instant::now() >= t) {
            self.drop.name_until = None;
            self.mark(Kind::Vis);
        }
    }

    pub fn drop_redraw(&mut self) {
        let started = Instant::now();
        self.drop_redraw_inner();
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        self.drop.cost_ms = self.drop.cost_ms * 0.95 + ms * 0.05;
    }

    fn drop_redraw_inner(&mut self) {
        let Some(w) = self.wins.get_mut(&Kind::Vis) else { return };
        let d = &mut self.drop;
        let (fw, fh) = if d.fullscreen { (w.frame.layout_size().0.max(1), w.frame.layout_size().1.max(1)) } else { (d.width, d.height) };
        if !d.fullscreen {
            w.frame.resize(fw, fh);
            gen_frame(&mut w.frame, &self.skin, fw as i32, fh as i32, "G Drop", d.focused);
            if d.pressed_close {
                w.frame.sprite(&self.skin, "GEN_CLOSE_SELECTED", fw as i32 - 11, 3);
            }
            full_button(&mut w.frame, fw as i32 - 22, fw as i32 - 11);
            let bar = (11, 20, fw as i32 - 19, BAR);
            w.frame.fill(11, 20, fw as i32 - 19, fh as i32 - 34, gamp_ui::frame::argb(self.skin.playlist.normal_bg));
            lw::field(&mut w.frame, &self.skin, bar, &d.find);
            d.hots = vec![(Hot::Search, bar)];
            if d.finding {
                let now = d.engine.current();
                let rows: Vec<Row> = d.matches.iter().map(|&i| Row { text: gamp_vis::PRESETS[i].name.into(), current: i == now }).collect();
                jw::draw_list(&mut w.frame, &self.skin, list(fw, fh), &rows, d.row, d.top, &mut d.hots);
            }
        }
        // Render at the screen's pixels (halved on big windows, which
        // the eye can't tell and the CPU can).
        let rect = inner(fw, fh, d.fullscreen, d.finding);
        let (pw, ph) = w.inner_px();
        let k = pw as f32 / fw.max(1) as f32;
        let (mut rw, mut rh) = ((rect.2 as f32 * k) as usize, (rect.3 as f32 * k) as usize);
        if d.fullscreen {
            // The screen's own shape, not the small window's.
            (rw, rh) = (pw as usize, ph as usize);
        }
        while rw * rh > 640 * 400 {
            rw /= 2;
            rh /= 2;
        }
        d.engine.resize(rw.max(32), rh.max(24));
        let now = Instant::now();
        let dt = now.duration_since(d.last).as_secs_f32();
        d.last = now;
        self.player.waveform(&mut d.wave);
        d.spectrum.compute(&d.wave, &mut d.spec);
        let rate = self.player.output_rate();
        d.engine.render(&d.wave, &d.spec, rate, dt);
        let (ew, eh) = d.engine.size();
        let mut px = d.engine.out.clone();
        // The preset's name, briefly, after a change.
        if d.name_until.is_some_and(|t| now < t) {
            let mut label = Frame { width: ew as u32, height: eh as u32, pixels: px, scale: 1 };
            let name = d.engine.preset_name();
            gamp_ui::font::draw(&mut label, 7, eh as i32 - 7, name, 12.0, [0, 0, 0], ew as i32, true);
            gamp_ui::font::draw(&mut label, 6, eh as i32 - 8, name, 12.0, [255, 226, 120], ew as i32, true);
            px = label.pixels;
        }
        let s = w.frame.scale.max(1) as i32;
        w.present_with(Some((&px, ew, eh, (rect.0 * s, rect.1 * s, rect.2 * s, rect.3 * s))));
    }

    fn drop_changed(&mut self) {
        self.drop.name_until = Some(Instant::now() + std::time::Duration::from_secs(3));
        self.save_soon();
        self.mark(Kind::Vis);
    }

    pub fn drop_press(&mut self, x: i32, y: i32) {
        let d = &self.drop;
        let (w, h) = (d.width as i32, d.height as i32);
        if d.fullscreen {
            if self.double_click(Kind::Vis, x, y) {
                self.drop_fullscreen(false);
            }
            return;
        }
        if (3..12).contains(&y) {
            if x >= w - 11 && x < w - 2 {
                self.drop.pressed_close = true;
                self.mark(Kind::Vis);
                return;
            }
            if x >= w - 22 && x < w - 13 {
                return self.drop_fullscreen(true);
            }
        }
        // Any edge resizes (the bottom-right grip too); the rest moves.
        match self.drop_hot(x, y) {
            Some(Hot::Search) => return self.drop_find(true),
            Some(Hot::Row(r)) => return self.drop_row(r),
            _ => {}
        }
        const EDGE: i32 = 6;
        let grip = x >= w - 20 && y >= h - 20;
        let dir = (
            if x < EDGE { -1 } else if x >= w - EDGE || grip { 1 } else { 0 },
            if y < 3 { -1 } else if y >= h - EDGE || grip { 1 } else { 0 },
        );
        if dir != (0, 0) {
            if let Some(win) = self.win(Kind::Vis) {
                win.keep_picture(dir);
                self.resize = Some(crate::app::Resize { start: win.global_cursor(), size: (self.drop.width, self.drop.height), dir, origin: win.pos });
            }
            return;
        }
        // A click on the picture is done with the search.
        self.drop_find(false);
        if self.double_click(Kind::Vis, x, y) {
            return self.drop_fullscreen(true);
        }
        self.start_drag(Kind::Vis);
    }

    fn drop_hot(&self, x: i32, y: i32) -> Option<Hot> {
        self.drop.hots.iter().rev().find(|(_, r)| lw::inside(*r, x, y)).map(|(h, _)| h.clone())
    }

    /// Opens the search bar's list (leaving full screen), or closes it.
    pub fn drop_find(&mut self, on: bool) {
        if on && self.drop.fullscreen {
            self.drop_fullscreen(false);
        }
        if on != self.drop.finding {
            self.drop.finding = on;
            self.drop.find.focused = on;
            self.drop.find.value.clear();
            self.drop.find.caret = 0;
            self.drop_filter();
        }
        self.mark(Kind::Vis);
    }

    /// The presets whose name has every typed word, in name order.
    fn drop_filter(&mut self) {
        let d = &mut self.drop;
        let words: Vec<String> = d.find.value.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let name = |i: usize| gamp_vis::PRESETS[i].name.to_lowercase();
        d.matches = (0..gamp_vis::PRESETS.len()).filter(|&i| words.iter().all(|w| name(i).contains(w.as_str()))).collect();
        d.matches.sort_by_key(|&i| name(i));
        let now = d.engine.current();
        d.row = d.matches.iter().position(|&i| i == now).or((!d.matches.is_empty()).then_some(0));
        d.top = 0;
        self.drop_reveal();
    }

    fn drop_reveal(&mut self) {
        let d = &mut self.drop;
        if let Some(r) = d.row {
            d.top = jw::reveal(d.top, r, jw::rows_in(list(d.width, d.height)), d.matches.len());
        }
        self.mark(Kind::Vis);
    }

    /// Shows the preset in row `r` at once; the list stays for the next one.
    fn drop_row(&mut self, r: usize) {
        let Some(&i) = self.drop.matches.get(r) else { return };
        self.drop.row = Some(r);
        self.drop_reveal();
        self.drop_pick(i);
    }

    /// Keys while the search is open: typing filters, up and down try
    /// presets, Enter takes the one picked, Escape closes.
    pub fn drop_find_key(&mut self, key: &Key, text: Option<&str>) -> bool {
        if !self.drop.finding {
            // ("/" alone opens it.)
            let open = !self.drop.fullscreen && matches!(key, Key::Character(c) if c.as_str() == "/");
            if open {
                self.drop_find(true);
            }
            return open;
        }
        let cmd = self.modifiers.control_key() || self.modifiers.super_key();
        let page = jw::rows_in(list(self.drop.width, self.drop.height)) as isize;
        let (at, last) = (self.drop.row.unwrap_or(0) as isize, self.drop.matches.len() as isize - 1);
        let mut go = |d: isize| self.drop_row((at + d).clamp(0, last.max(0)) as usize);
        match key {
            Key::Named(NamedKey::ArrowDown) => go(1),
            Key::Named(NamedKey::ArrowUp) => go(-1),
            Key::Named(NamedKey::PageDown) => go(page),
            Key::Named(NamedKey::PageUp) => go(-page),
            Key::Named(NamedKey::Enter) => {
                go(0);
                self.drop_find(false);
            }
            Key::Named(NamedKey::Escape) => self.drop_find(false),
            Key::Named(NamedKey::ArrowLeft) => self.drop.find.move_caret(-1),
            Key::Named(NamedKey::ArrowRight) => self.drop.find.move_caret(1),
            Key::Named(n @ (NamedKey::Backspace | NamedKey::Delete)) => {
                if *n == NamedKey::Backspace { self.drop.find.backspace() } else { self.drop.find.delete() }
                self.drop_filter();
            }
            _ => match text.filter(|t| !cmd && !t.chars().any(char::is_control)) {
                Some(t) => {
                    self.drop.find.insert(t);
                    self.drop_filter();
                }
                // (⌘ keys and the like go on to their commands.)
                None => return false,
            },
        }
        self.mark(Kind::Vis);
        true
    }

    /// Scrolls the search bar's list, when the pointer is on it.
    pub fn drop_wheel(&mut self, lines: f64) -> bool {
        let (x, y) = self.win(Kind::Vis).map(|w| w.cursor).unwrap_or_default();
        let d = &mut self.drop;
        let l = list(d.width, d.height);
        if !d.finding || d.fullscreen || !lw::inside(l, x, y) {
            return false;
        }
        let max = d.matches.len().saturating_sub(jw::rows_in(l));
        d.top = (d.top as isize - (lines * 3.0).round() as isize).clamp(0, max as isize) as usize;
        self.mark(Kind::Vis);
        true
    }

    /// A preset picked by name stays, now and after a restart.
    pub fn drop_pick(&mut self, i: usize) {
        self.drop_step(|e| e.select(i, false));
        if self.drop.engine.auto {
            self.drop_cycle(false);
        }
    }

    /// A preset change from the menu or keys; shows its name.
    pub fn drop_step(&mut self, f: impl FnOnce(&mut gamp_vis::GDrop)) {
        f(&mut self.drop.engine);
        self.drop_changed();
    }

    /// Keeps a choice at once, not at the next ten-second save.
    fn save_soon(&mut self) {
        self.save_due = Some(Instant::now());
    }

    pub fn drop_cycle(&mut self, on: bool) {
        self.drop.engine.auto = on;
        self.save_soon();
        self.say(if on { "G-DROP: CYCLES PRESETS" } else { "G-DROP: STAYS ON THIS PRESET" });
    }

    /// Right-click in G-Drop.
    pub fn drop_menu(&self) -> Vec<Item> {
        let mut items = vec![
            Item::action("drop:full", if self.drop.fullscreen { "Leave full screen (Esc)" } else { "Full screen (F)" }),
            Item::Separator,
            Item::action("drop:next", "Next preset (Space)"),
            Item::action("drop:back", "Previous preset (←)"),
            Item::action("drop:random", "Random preset (H)"),
            Item::Separator,
            Item::action("drop:cycle", "Cycle presets (R)").checked(self.drop.engine.auto),
        ];
        if !self.drop.fullscreen {
            items.insert(5, Item::action("drop:find", "Search presets (/)"));
        }
        items
    }

    pub fn drop_release(&mut self) {
        if std::mem::take(&mut self.drop.pressed_close) {
            let (x, y) = self.win(Kind::Vis).map(|w| w.cursor).unwrap_or_default();
            if x >= self.drop.width as i32 - 11 && y < 14 {
                self.toggle_window(Kind::Vis);
            }
            self.mark(Kind::Vis);
        }
    }

    pub fn drop_resize(&mut self) {
        let Some(r) = &self.resize else { return };
        let Some(w) = self.win(Kind::Vis) else { return };
        let now = w.global_cursor();
        let scale = w.scale() * self.zoom();
        let (dir, origin, size) = (r.dir, r.origin, r.size);
        let grow = |d: i8, moved: f64, from: u32| (from as f64 + d as f64 * moved / scale) as i32;
        let nw = grow(dir.0, now.0 - r.start.0, size.0).max(275) as u32;
        let nh = grow(dir.1, now.1 - r.start.1, size.1).max(116) as u32;
        let (nw, nh) = (275 + (nw - 275 + 12) / 25 * 25, 116 + (nh - 116 + 14) / 29 * 29);
        if (nw, nh) != (self.drop.width, self.drop.height) {
            self.drop.width = nw;
            self.drop.height = nh;
            self.drop.top = self.drop.top.min(self.drop.matches.len().saturating_sub(jw::rows_in(list(nw, nh))));
            // Dragging the left or top edge keeps the opposite one still.
            let shift = |d: i8, from: u32, to: u32| if d < 0 { ((from as f64 - to as f64) * scale).round() as i32 } else { 0 };
            let pos = (origin.0 + shift(dir.0, size.0, nw), origin.1 + shift(dir.1, size.1, nh));
            let size = self.logical_size(Kind::Vis);
            if let Some(w) = self.wins.get_mut(&Kind::Vis) {
                if dir.0 < 0 || dir.1 < 0 {
                    w.move_resize(pos.0, pos.1, size);
                } else {
                    w.set_size(size);
                }
            }
        }
    }

    pub fn drop_fullscreen(&mut self, on: bool) {
        if on {
            self.drop_find(false);
        }
        self.drop.fullscreen = on;
        if let Some(w) = self.wins.get(&Kind::Vis).and_then(|w| w.window.clone()) {
            w.set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
        }
        if !on {
            if let Some(w) = self.wins.get_mut(&Kind::Vis) {
                w.frame = Frame::new(self.drop.width, self.drop.height);
            }
        }
        self.mark(Kind::Vis);
    }

    /// Space/→ next, ← or Backspace previous, H hard cut, R random on/off,
    /// F or Enter full screen, Esc leaves full screen.
    pub fn drop_key(&mut self, key: &Key) -> bool {
        match key {
            Key::Named(NamedKey::Space | NamedKey::ArrowRight) => self.drop.engine.next(false),
            Key::Named(NamedKey::ArrowLeft | NamedKey::Backspace) => self.drop.engine.back(),
            Key::Named(NamedKey::Escape) if self.drop.fullscreen => self.drop_fullscreen(false),
            Key::Named(NamedKey::Enter) => self.drop_fullscreen(!self.drop.fullscreen),
            Key::Character(c) => match c.to_lowercase().as_str() {
                "h" => self.drop.engine.random(true),
                "r" => self.drop_cycle(!self.drop.engine.auto),
                "f" => self.drop_fullscreen(!self.drop.fullscreen),
                _ => return false,
            },
            _ => return false,
        }
        self.drop_changed();
        true
    }
}

/// G-Drop's full-screen button at `x`, beside close (at `close`): the
/// close button's face with a box where its X is, in the skin's colors.
fn full_button(frame: &mut Frame, x: i32, close: i32) {
    let at = |f: &Frame, dx: i32, dy: i32| f.get(close + dx, 3 + dy);
    for dy in 0..9 {
        for dx in 0..9 {
            let c = at(frame, dx, dy);
            frame.put(x + dx, 3 + dy, c);
        }
    }
    let (face, mark) = (at(frame, 4, 1), at(frame, 4, 4));
    frame.fill(x + 2, 5, 5, 5, face);
    frame.fill(x + 2, 5, 5, 1, mark);
    frame.fill(x + 2, 9, 5, 1, mark);
    frame.fill(x + 2, 5, 1, 5, mark);
    frame.fill(x + 6, 5, 1, 5, mark);
}
