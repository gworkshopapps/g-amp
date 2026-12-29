//! The Media Library: a generic Winamp window (GEN.BMP frame and title
//! letters) with a source tree, a track table or a settings form, a
//! search box and buttons, coloured from the skin's PLEDIT colours.

use std::collections::BTreeSet;

use gamp_skin::Skin;

use crate::font;
use crate::lang::t as tr;
use crate::frame::{Frame, argb};

pub const MIN_WIDTH: u32 = 400;
pub const MIN_HEIGHT: u32 = 232;
pub(crate) const PX: f32 = 11.0;
pub(crate) const ROW: i32 = 15;
const TREE_W: i32 = 150;
/// Classic grey for buttons and headers.

pub type R = (i32, i32, i32, i32);

pub fn inside(r: R, x: i32, y: i32) -> bool {
    x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3
}

/// Something you can press, with what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hot {
    TitleBar,
    Close,
    Resize,
    Tree(usize),
    Back,
    Search,
    Header(usize),
    Row(usize),
    Scroll,
    Button(String),
    Form(String),
}

#[derive(Clone, Debug, Default)]
pub struct Field {
    pub value: String,
    pub placeholder: String,
    pub password: bool,
    pub focused: bool,
    /// Characters before the caret.
    pub caret: usize,
    /// A word on its way through the system's input method (Japanese,
    /// Chinese, Korean): shown at the caret, not in `value` yet.
    pub composing: String,
}

impl Field {
    pub fn new(placeholder: &str) -> Field {
        Field { placeholder: placeholder.into(), ..Default::default() }
    }

    pub fn insert(&mut self, text: &str) {
        let at = self.value.char_indices().nth(self.caret).map(|(i, _)| i).unwrap_or(self.value.len());
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        self.value.insert_str(at, &clean);
        self.caret += clean.chars().count();
    }

    pub fn backspace(&mut self) {
        if self.caret == 0 {
            return;
        }
        let at = self.value.char_indices().nth(self.caret - 1).map(|(i, _)| i).unwrap_or(0);
        self.value.remove(at);
        self.caret -= 1;
    }

    pub fn delete(&mut self) {
        if let Some((at, _)) = self.value.char_indices().nth(self.caret) {
            self.value.remove(at);
        }
    }

    pub fn move_caret(&mut self, d: isize) {
        let n = self.value.chars().count() as isize;
        self.caret = (self.caret as isize + d).clamp(0, n) as usize;
    }

    pub fn end(&mut self) {
        self.caret = self.value.chars().count();
    }

    fn shown(&self) -> String {
        if self.password { "•".repeat(self.value.chars().count()) } else { self.value.clone() }
    }
}

/// A settings form, laid out top to bottom.
#[derive(Clone, Debug)]
pub enum W {
    Heading(String),
    Text(String),
    /// A text field; the app keeps the Field and passes a copy.
    Field(String, Field),
    Button { id: String, label: String, enabled: bool },
    Check { id: String, label: String, checked: bool },
    /// Several widgets side by side (fields share the room left).
    Row(Vec<W>),
    /// A line of text with a button at the end ("/Volumes/Music  [Remove]").
    Item { id: String, label: String, button: String },
    Gap,
}

impl W {
    pub fn button(id: &str, label: &str) -> W {
        W::Button { id: id.into(), label: label.into(), enabled: true }
    }
}

#[derive(Clone, Debug, Default)]
pub struct TreeRow {
    pub label: String,
    pub depth: u8,
    pub group: bool,
    pub open: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub cells: Vec<String>,
    pub folder: bool,
    pub dim: bool,
    pub tip: String,
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    /// Label and share of the width.
    pub columns: Vec<(String, f32)>,
    pub rows: Vec<Row>,
    pub selected: BTreeSet<usize>,
    pub top: usize,
    /// Shown when there are no rows.
    pub empty: String,
}

#[derive(Clone, Debug, Default)]
pub struct View {
    pub width: u32,
    pub height: u32,
    pub focused: bool,
    pub tree: Vec<TreeRow>,
    pub tree_top: usize,
    /// The table, or a settings form.
    pub table: Table,
    pub form: Option<Vec<W>>,
    pub form_scroll: i32,
    pub back: bool,
    pub crumb: String,
    pub search: Field,
    pub search_shown: bool,
    /// Buttons under the table: (id, label).
    pub buttons: Vec<(String, String)>,
    pub status: String,
    pub pressed: Option<Hot>,
    /// What Tab went to (None: a field, or the table).
    pub focus: Option<Hot>,
    /// Tab was used: a frame shows where the keys are.
    pub keys: bool,
}

impl View {
    pub fn size(&self) -> (u32, u32) {
        (self.width.max(MIN_WIDTH), self.height.max(MIN_HEIGHT))
    }

    fn inner(&self) -> R {
        let (w, h) = self.size();
        (11, 20, w as i32 - 19, h as i32 - 34)
    }

    pub fn table_rect(&self) -> R {
        let (x, y, w, h) = self.inner();
        let tx = x + TREE_W + 4;
        let tw = x + w - tx - 2;
        let more = flow(&self.button_widths(), tw, BUTTON_GAP).last().map_or(0, |(line, _)| *line);
        (tx, y + 20, tw, h - 20 - 22 - more * BUTTON_LINE)
    }

    fn button_widths(&self) -> Vec<i32> {
        self.buttons.iter().map(|(_, label)| button_w(label)).collect()
    }

    pub fn visible_rows(&self) -> usize {
        ((self.table_rect().3 - ROW) / ROW).max(1) as usize
    }

    pub fn max_top(&self) -> usize {
        self.table.rows.len().saturating_sub(self.visible_rows())
    }

    pub fn tree_rows(&self) -> usize {
        ((self.inner().3 - 4) / ROW).max(1) as usize
    }
}

// ---- the generic frame -----------------------------------------------------------

/// GEN.BMP's frame around a `w`×`h` window, with `title` in its letters.
pub fn gen_frame(frame: &mut Frame, skin: &Skin, w: i32, h: i32, title: &str, focused: bool) {
    let s = if focused { "_SELECTED" } else { "" };
    // The skin's title letters are A to Z: other languages' titles show without accents, or in English.
    let title = crate::lang::tm(title);
    let letters: Vec<_> = title.chars().map(|c| if c == ' ' { None } else { skin.gen_letter(crate::frame::plain(c), focused) }).collect();
    let title_w = 7 + letters.iter().map(|l| l.map(|(_, r)| r.width as i32).unwrap_or(5)).sum::<i32>();
    // Top: corner, fill, end, title, end, fill, corner.
    let tx = (w - title_w) / 2;
    frame.tile(skin, &format!("GEN_TOP_LEFT_RIGHT_FILL{s}"), 25, 0, w - 50, 20);
    frame.sprite(skin, &format!("GEN_TOP_LEFT{s}"), 0, 0);
    frame.sprite(skin, &format!("GEN_TOP_LEFT_END{s}"), tx - 25, 0);
    frame.tile(skin, &format!("GEN_TOP_CENTER_FILL{s}"), tx, 0, title_w, 20);
    frame.sprite(skin, &format!("GEN_TOP_RIGHT_END{s}"), tx + title_w, 0);
    frame.sprite(skin, &format!("GEN_TOP_RIGHT{s}"), w - 25, 0);
    let mut x = tx + 4;
    for l in &letters {
        match l {
            Some((img, r)) => {
                for yy in 0..r.height {
                    for xx in 0..r.width {
                        let p = img.get_pixel(r.x + xx, r.y + yy).0;
                        frame.put(x + xx as i32, 2 + 3 + yy as i32, argb([p[0], p[1], p[2]]));
                    }
                }
                x += r.width as i32;
            }
            None => x += 5,
        }
    }
    // Sides: tiles, with the bottom pieces at the bottom.
    frame.tile(skin, "GEN_MIDDLE_LEFT", 0, 20, 11, h - 20 - 14 - 24);
    frame.sprite(skin, "GEN_MIDDLE_LEFT_BOTTOM", 0, h - 14 - 24);
    frame.tile(skin, "GEN_MIDDLE_RIGHT", w - 8, 20, 8, h - 20 - 14 - 24);
    frame.sprite(skin, "GEN_MIDDLE_RIGHT_BOTTOM", w - 8, h - 14 - 24);
    // Bottom.
    frame.tile(skin, "GEN_BOTTOM_FILL", 125, h - 14, w - 250, 14);
    frame.sprite(skin, "GEN_BOTTOM_LEFT", 0, h - 14);
    frame.sprite(skin, "GEN_BOTTOM_RIGHT", w - 125, h - 14);
}

pub fn close_rect(w: i32) -> R {
    (w - 11, 3, 9, 9)
}

const BUTTON_GAP: i32 = 4;
const BUTTON_LINE: i32 = 20;

/// Things `widths` wide set beside each other, on the next line when there's
/// no room left: the (line, x) of each.
fn flow(widths: &[i32], room: i32, gap: i32) -> Vec<(i32, i32)> {
    let (mut line, mut x) = (0, 0);
    widths
        .iter()
        .map(|w| {
            if x > 0 && x + w > room {
                (line, x) = (line + 1, 0);
            }
            let at = (line, x);
            x += w + gap;
            at
        })
        .collect()
}

// ---- widgets ------------------------------------------------------------------

fn bevel(frame: &mut Frame, skin: &Skin, r: R, down: bool) {
    let (x, y, w, h) = r;
    let c = &skin.widgets;
    frame.fill(x, y, w, h, argb(c.face));
    let (a, b) = if down { (c.dark, c.light) } else { (c.light, c.dark) };
    frame.fill(x, y, w, 1, argb(a));
    frame.fill(x, y, 1, h, argb(a));
    frame.fill(x, y + h - 1, w, 1, argb(b));
    frame.fill(x + w - 1, y, 1, h, argb(b));
}

pub(crate) fn button(frame: &mut Frame, skin: &Skin, r: R, label: &str, down: bool, enabled: bool) {
    let label = tr(label);
    bevel(frame, skin, r, down);
    let tw = font::measure(label, PX, false);
    let o = down as i32;
    font::draw(frame, r.0 + (r.2 - tw) / 2 + o, r.1 + r.3 - 4 + o, label, PX, if enabled { skin.widgets.ink } else { skin.widgets.ink_off }, r.2, false);
}

/// `s` in the language in use, a part at a time ("Internet Radio › Search"),
/// keeping trailing dots ("Loading..").
fn shown(s: &str) -> String {
    let base = s.trim_end_matches(['.', '…']);
    let parts: Vec<&str> = base.split(" › ").map(tr).collect();
    format!("{}{}", parts.join(" › "), &s[base.len()..])
}

pub(crate) fn button_w(label: &str) -> i32 {
    font::measure(tr(label), PX, false) + 16
}

pub fn field(frame: &mut Frame, skin: &Skin, r: R, f: &Field) {
    let st = &skin.playlist;
    frame.fill(r.0, r.1, r.2, r.3, argb(st.normal_bg));
    let edge = argb(mix(st.normal, st.normal_bg, 0.6));
    frame.fill(r.0, r.1, r.2, 1, edge);
    frame.fill(r.0, r.1 + r.3 - 1, r.2, 1, edge);
    frame.fill(r.0, r.1, 1, r.3, edge);
    frame.fill(r.0 + r.2 - 1, r.1, 1, r.3, edge);
    let base = r.1 + r.3 - 4;
    if f.value.is_empty() && !f.focused {
        font::draw(frame, r.0 + 4, base, &font::ellipsize(tr(&f.placeholder), PX, r.2 - 8, false), PX, mix(st.normal, st.normal_bg, 0.45), r.2 - 8, false);
        return;
    }
    let shown = f.shown();
    // Keep the caret in view: scroll the text left if needed.
    let typed: String = shown.chars().take(f.caret).collect();
    let before = format!("{typed}{}", f.composing);
    let shown = format!("{before}{}", shown.chars().skip(f.caret).collect::<String>());
    let caret_x = font::measure(&before, PX, false);
    let shift = (caret_x - (r.2 - 10)).max(0);
    let sw = (r.2 - 6).max(1);
    let mut sub = Frame::new_like(frame, sw as u32, r.3 as u32);
    sub.fill(0, 0, sw, r.3, argb(st.normal_bg));
    font::draw(&mut sub, 2 - shift, base - r.1, &shown, PX, st.normal, 4000, false);
    if f.focused {
        sub.fill(2 - shift + caret_x, 2, 1, r.3 - 4, argb(st.current));
        if !f.composing.is_empty() {
            let from = font::measure(&typed, PX, false);
            sub.fill(2 - shift + from, r.3 - 3, caret_x - from, 1, argb(st.current));
        }
    }
    frame.copy_from(&sub, 0, 1, sw, r.3 - 2, r.0 + 3, r.1 + 1);
}

pub(crate) fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

/// Words wrapped to `width`.
pub fn wrap(text: &str, width: i32) -> Vec<String> {
    wrap_in(text, width, PX, false)
}

fn wrap_in(text: &str, width: i32, px: f32, bold: bool) -> Vec<String> {
    let fits = |t: &str| font::measure(t, px, bold) <= width;
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para.split(' ') {
            let candidate = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if fits(&candidate) {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            // A word wider than the line (a web address, a long path): it
            // breaks where it must, after a / ? & = or - when one is near.
            let mut rest = word;
            while !fits(rest) {
                let mut cut = rest.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&i| fits(&rest[..i])).last().unwrap_or(rest.len().min(rest.chars().next().map_or(1, char::len_utf8)));
                if let Some(i) = rest[..cut].rfind(['/', '?', '&', '=', '-', '_', '.']).filter(|&i| i + 1 >= cut / 2) {
                    cut = i + 1;
                }
                lines.push(rest[..cut].to_owned());
                rest = &rest[cut..];
            }
            line = rest.to_owned();
        }
        lines.push(line);
    }
    lines
}

/// Lays out and draws a form inside `area`; returns its hot spots and its
/// full height (for scrolling).
fn form(frame: &mut Frame, skin: &Skin, area: R, items: &[W], scroll: i32, pressed: &Option<Hot>, hots: &mut Vec<(Hot, R)>) -> i32 {
    form_marked(frame, skin, area, items, scroll, pressed, hots, &mut Vec::new())
}

/// Lays out a form, noting where each heading starts (unscrolled).
fn form_marked(frame: &mut Frame, skin: &Skin, area: R, items: &[W], scroll: i32, pressed: &Option<Hot>, hots: &mut Vec<(Hot, R)>, marks: &mut Vec<(String, i32)>) -> i32 {
    let st = &skin.playlist;
    let (ax, ay, aw, ah) = area;
    let mut y = ay + 6 - scroll;
    let clip = |y: i32, h: i32| y + h > ay && y < ay + ah;
    for item in items {
        match item {
            W::Heading(t) => {
                marks.push((t.clone(), y + scroll - ay));
                y += 4;
                for line in wrap_in(tr(t), aw - 12, 12.0, true) {
                    if clip(y, 16) {
                        font::draw(frame, ax + 6, y + 12, &line, 12.0, st.current, aw - 12, true);
                    }
                    y += 15;
                }
                y += 3;
            }
            W::Text(t) => {
                for line in wrap(tr(t), aw - 12) {
                    if clip(y, ROW) {
                        font::draw(frame, ax + 6, y + 11, &line, PX, mix(st.normal, st.normal_bg, 0.15), aw - 12, false);
                    }
                    y += 14;
                }
                y += 2;
            }
            W::Gap => y += 6,
            W::Row(children) => {
                y += row(frame, skin, (ax + 6, y, aw - 12), children, pressed, hots, |y, h| clip(y, h));
            }
            other => {
                y += row(frame, skin, (ax + 6, y, aw - 12), std::slice::from_ref(other), pressed, hots, |y, h| clip(y, h));
            }
        }
    }
    y + scroll - ay
}

/// Widgets side by side, on more lines when they don't fit on one; returns the height.
fn row(frame: &mut Frame, skin: &Skin, at: (i32, i32, i32), items: &[W], pressed: &Option<Hot>, hots: &mut Vec<(Hot, R)>, visible: impl Fn(i32, i32) -> bool) -> i32 {
    let (x, y, width) = at;
    let widths: Vec<i32> = items
        .iter()
        .map(|w| match w {
            W::Field(..) => 70,
            W::Button { label, .. } => button_w(label),
            W::Check { label, .. } => font::measure(tr(label), PX, false) + 20,
            W::Text(t) => font::measure(tr(t), PX, false),
            _ => width,
        })
        .collect();
    let places = flow(&widths, width, 6);
    let mut down = 0;
    for line in 0..=places.last().map_or(0, |p| p.0) {
        let here: Vec<usize> = (0..items.len()).filter(|i| places[*i].0 == line).collect();
        let (Some(a), Some(b)) = (here.first(), here.last()) else { continue };
        let at = (x, y + down, width);
        down += match &items[*a] {
            // Too long for any line: in words, like any text.
            W::Text(t) if a == b && widths[*a] > width => {
                let lines = wrap(tr(t), width);
                for (n, l) in lines.iter().enumerate() {
                    let ly = at.1 + n as i32 * 14;
                    if visible(ly, ROW) {
                        font::draw(frame, x, ly + 14, l, PX, mix(skin.playlist.normal, skin.playlist.normal_bg, 0.15), width, false);
                    }
                }
                lines.len() as i32 * 14 + 10
            }
            _ => row_line(frame, skin, at, &items[*a..=*b], pressed, hots, &visible),
        };
    }
    down
}

fn row_line(frame: &mut Frame, skin: &Skin, at: (i32, i32, i32), items: &[W], pressed: &Option<Hot>, hots: &mut Vec<(Hot, R)>, visible: &impl Fn(i32, i32) -> bool) -> i32 {
    let (x0, y, width) = at;
    let st = &skin.playlist;
    let h = 19;
    // Fixed widths first; fields share what's left.
    let fixed: i32 = items
        .iter()
        .map(|w| match w {
            W::Button { label, .. } => button_w(label),
            W::Check { label, .. } => font::measure(tr(label), PX, false) + 20,
            W::Item { button, .. } => button_w(button),
            W::Text(t) => font::measure(tr(t), PX, false),
            _ => 0,
        })
        .sum();
    let fields = items.iter().filter(|w| matches!(w, W::Field(..) | W::Item { .. })).count().max(1) as i32;
    let gaps = 6 * (items.len() as i32 - 1).max(0);
    let field_w = ((width - fixed - gaps) / fields).max(60);
    let mut x = x0;
    let mut tall = h;
    for w in items {
        match w {
            W::Field(id, f) => {
                let r = (x, y, field_w, h);
                if visible(y, h) {
                    field(frame, skin, r, f);
                    hots.push((Hot::Form(id.clone()), r));
                }
                x += field_w + 6;
            }
            W::Button { id, label, enabled } => {
                let r = (x, y, button_w(label), h);
                if visible(y, h) {
                    let down = *pressed == Some(Hot::Form(id.clone()));
                    button(frame, skin, r, label, down, *enabled);
                    if *enabled {
                        hots.push((Hot::Form(id.clone()), r));
                    }
                }
                x += r.2 + 6;
            }
            W::Check { id, label, checked } => {
                let lines = wrap(tr(label), width - 20);
                let w = lines.iter().map(|l| font::measure(l, PX, false)).max().unwrap_or(0) + 20;
                let r = (x, y, w, h + (lines.len() as i32 - 1) * 14);
                tall = tall.max(r.3);
                if visible(y, r.3) {
                    let b = (x, y + 4, 11, 11);
                    frame.fill(b.0, b.1, b.2, b.3, argb(st.normal_bg));
                    let edge = argb(mix(st.normal, st.normal_bg, 0.5));
                    frame.fill(b.0, b.1, 11, 1, edge);
                    frame.fill(b.0, b.1 + 10, 11, 1, edge);
                    frame.fill(b.0, b.1, 1, 11, edge);
                    frame.fill(b.0 + 10, b.1, 1, 11, edge);
                    if *checked {
                        frame.fill(b.0 + 3, b.1 + 3, 5, 5, argb(st.current));
                    }
                    for (n, l) in lines.iter().enumerate() {
                        font::draw(frame, x + 16, y + 14 + n as i32 * 14, l, PX, st.normal, r.2, false);
                    }
                    hots.push((Hot::Form(id.clone()), r));
                }
                x += r.2 + 6;
            }
            W::Item { id, label, button: b } => {
                let bw = button_w(b);
                if visible(y, h) {
                    let text = font::ellipsize(label, PX, width - bw - 12, false);
                    font::draw(frame, x, y + 14, &text, PX, st.normal, width - bw - 8, false);
                    let r = (x0 + width - bw, y, bw, h);
                    let down = *pressed == Some(Hot::Form(id.clone()));
                    button(frame, skin, r, b, down, true);
                    hots.push((Hot::Form(id.clone()), r));
                }
                x = x0 + width;
            }
            W::Text(t) => {
                if visible(y, h) {
                    font::draw(frame, x, y + 14, tr(t), PX, mix(st.normal, st.normal_bg, 0.15), x0 + width - x, false);
                }
                x += font::measure(tr(t), PX, false) + 6;
            }
            _ => {}
        }
    }
    tall + 5
}

// ---- the window ------------------------------------------------------------------

pub fn draw(frame: &mut Frame, skin: &Skin, v: &View) -> Vec<(Hot, R)> {
    let hots = draw_all(frame, skin, v);
    if let Some(r) = focus_rect(v, &hots) {
        ring(frame, skin, r);
    }
    hots
}

/// What the keys are at, when Tab brought them there.
fn focus_rect(v: &View, hots: &[(Hot, R)]) -> Option<R> {
    if !v.focused || !v.keys {
        return None;
    }
    let field = |items: &[W]| {
        let flat = items.iter().flat_map(|w| if let W::Row(r) = w { r.as_slice() } else { std::slice::from_ref(w) });
        flat.filter_map(|w| if let W::Field(id, f) = w { f.focused.then(|| Hot::Form(id.clone())) } else { None }).next()
    };
    let at = v.focus.clone().or(v.search.focused.then_some(Hot::Search)).or(v.form.as_deref().and_then(field));
    match at {
        Some(at) => hots.iter().find(|(h, _)| *h == at).map(|(_, r)| *r),
        None => v.form.is_none().then(|| v.table_rect()).map(|t| (t.0, t.1 + ROW, t.2, t.3 - ROW)),
    }
}

/// How well two colours can be told apart, 1 to 21 (WCAG's contrast).
fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let l = |c: [u8; 3]| {
        let f = |v: u8| if v <= 10 { v as f32 / 3294.6 } else { ((v as f32 / 255.0 + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]) + 0.05
    };
    let (a, b) = (l(a), l(b));
    a.max(b) / a.min(b)
}

/// A frame just inside `r`, in the first of the skin's colours that shows
/// there (some skins' text is the colour of their buttons), or black or white.
fn ring(frame: &mut Frame, skin: &Skin, r: R) {
    // What it is drawn on: along the frame, and just inside.
    let mut under: Vec<[u8; 3]> = Vec::new();
    for d in [0, 1] {
        for k in 0..12 {
            let (x, y) = (r.0 + d + (r.2 - 1 - 2 * d) * k / 11, r.1 + d + (r.3 - 1 - 2 * d) * k / 11);
            under.extend([(x, r.1 + d), (x, r.1 + r.3 - 1 - d), (r.0 + d, y), (r.0 + r.2 - 1 - d, y)].map(|(x, y)| {
                let p = frame.get(x, y);
                [(p >> 16) as u8, (p >> 8) as u8, p as u8]
            }));
        }
    }
    // (Along three quarters of it: a letter or an edge under it doesn't count.)
    let shows = |c: [u8; 3]| {
        let mut all: Vec<f32> = under.iter().map(|u| contrast(c, *u)).collect();
        all.sort_by(f32::total_cmp);
        all[all.len() / 4]
    };
    let st = &skin.playlist;
    let own = [st.current, st.normal].into_iter().find(|c| shows(*c) >= 3.0);
    let c = argb(own.unwrap_or(if shows([255; 3]) >= shows([0; 3]) { [255; 3] } else { [0; 3] }));
    frame.fill(r.0, r.1, r.2, 1, c);
    frame.fill(r.0, r.1 + r.3 - 1, r.2, 1, c);
    frame.fill(r.0, r.1, 1, r.3, c);
    frame.fill(r.0 + r.2 - 1, r.1, 1, r.3, c);
}

fn draw_all(frame: &mut Frame, skin: &Skin, v: &View) -> Vec<(Hot, R)> {
    let (w, h) = v.size();
    frame.resize(w, h);
    let (w, h) = (w as i32, h as i32);
    let st = &skin.playlist;
    let mut hots: Vec<(Hot, R)> = Vec::new();
    gen_frame(frame, skin, w, h, "Media Library", v.focused);
    if v.pressed == Some(Hot::Close) {
        frame.sprite(skin, "GEN_CLOSE_SELECTED", w - 11, 3);
    }
    hots.push((Hot::Close, close_rect(w)));
    hots.push((Hot::Resize, (w - 20, h - 20, 20, 20)));

    // The window's face between the panels: the colour inside GEN.BMP's
    // left border.
    let face = skin.sprite("GEN_MIDDLE_LEFT").map(|(img, r)| {
        let p = img.get_pixel(r.x + r.width - 1, r.y + r.height / 2).0;
        argb([p[0], p[1], p[2]])
    });
    let (ix, iy, iw, ih) = v.inner();
    frame.fill(ix, iy, iw, ih, face.unwrap_or(0xFF2A_2940));

    // The tree.
    let tree = (ix + 2, iy + 2, TREE_W, ih - 4);
    frame.fill(tree.0, tree.1, tree.2, tree.3, argb(st.normal_bg));
    for (n, (i, t)) in v.tree.iter().enumerate().skip(v.tree_top).take(v.tree_rows()).enumerate() {
        let _ = n;
        let y = tree.1 + 2 + (i - v.tree_top) as i32 * ROW;
        let r = (tree.0, y, tree.2, ROW);
        if t.selected {
            frame.fill(r.0, r.1, r.2, r.3, argb(st.selected_bg));
        }
        let indent = 4 + t.depth as i32 * 10;
        let col = if t.group || t.selected { st.current } else { st.normal };
        let label = if t.group { format!("{} {}", if t.open { "−" } else { "+" }, shown(&t.label)) } else { format!("› {}", shown(&t.label)) };
        let label = font::ellipsize(&label, PX, tree.2 - indent - 2, t.group);
        font::draw(frame, r.0 + indent, y + 11, &label, PX, col, tree.2 - indent - 2, t.group && t.depth == 0);
        hots.push((Hot::Tree(i), r));
    }

    // The toolbar: back, crumb, search.
    let tb_x = ix + TREE_W + 6;
    let tb_w = ix + iw - 2 - tb_x;
    let mut x = tb_x;
    if v.back {
        let r = (x, iy + 2, button_w("‹ Back"), 16);
        button(frame, skin, r, "‹ Back", v.pressed == Some(Hot::Back), true);
        hots.push((Hot::Back, r));
        x += r.2 + 6;
    }
    if !v.crumb.is_empty() {
        let crumb = font::ellipsize(&shown(&v.crumb), PX, tb_w / 2, true);
        x += font::draw(frame, x, iy + 14, &crumb, PX, st.current, tb_w / 2, true) + 8;
    }
    if v.search_shown {
        let r = (x, iy + 2, tb_x + tb_w - x, 16);
        field(frame, skin, r, &v.search);
        hots.push((Hot::Search, r));
    }

    if let Some(items) = &v.form {
        // A settings form fills the rest.
        let area = (tb_x, iy + 2, tb_w, ih - 4);
        frame.fill(area.0, area.1, area.2, area.3, argb(st.normal_bg));
        let mut form_hots = Vec::new();
        let mut sub = frame.clone();
        // Never past the end: the form may have shrunk (or the window grown)
        // since the scroll was set.
        let scroll = v.form_scroll.min(max_form_scroll(skin, v)).max(0);
        let total = form(&mut sub, skin, area, items, scroll, &v.pressed, &mut form_hots);
        // Clip the form to its panel.
        frame.copy_from(&sub, area.0, area.1, area.2, area.3, area.0, area.1);
        hots.extend(form_hots.into_iter().filter(|(_, r)| r.1 >= area.1 && r.1 + r.3 <= area.1 + area.3));
        if total > area.3 {
            // A thin scroll indicator.
            let th = (area.3 * area.3 / total).max(12);
            let ty = area.1 + ((area.3 - th) as f32 * scroll as f32 / (total - area.3) as f32) as i32;
            frame.fill(area.0 + area.2 - 4, ty, 3, th, argb(mix(st.normal, st.normal_bg, 0.5)));
        }
        return hots;
    }

    // The table.
    let t = v.table_rect();
    frame.fill(t.0, t.1, t.2, t.3, argb(st.normal_bg));
    let total: f32 = v.table.columns.iter().map(|c| c.1).sum::<f32>().max(0.01);
    let mut cx = t.0;
    let mut col_x = Vec::new();
    let usable = t.2 - 10;
    for (i, (label, share)) in v.table.columns.iter().enumerate() {
        let cw = if i + 1 == v.table.columns.len() { t.0 + usable - cx } else { (usable as f32 * share / total) as i32 };
        let r = (cx, t.1, cw, ROW);
        bevel(frame, skin, r, v.pressed == Some(Hot::Header(i)));
        font::draw(frame, cx + 4, t.1 + 11, &font::ellipsize(tr(label), PX, cw - 6, false), PX, skin.widgets.ink, cw - 6, false);
        hots.push((Hot::Header(i), r));
        col_x.push((cx, cw));
        cx += cw;
    }
    bevel(frame, skin, (cx, t.1, t.0 + t.2 - cx, ROW), false);
    let rows = v.visible_rows();
    for (n, i) in (v.table.top..v.table.rows.len()).take(rows).enumerate() {
        let row = &v.table.rows[i];
        let y = t.1 + ROW + n as i32 * ROW;
        let r = (t.0, y, usable, ROW);
        if v.table.selected.contains(&i) {
            frame.fill(r.0, r.1, r.2, r.3, argb(st.selected_bg));
        }
        let col = if v.table.selected.contains(&i) { st.current } else if row.dim { mix(st.normal, st.normal_bg, 0.45) } else { st.normal };
        for (c, (x, cw)) in col_x.iter().enumerate() {
            let mut text = row.cells.get(c).cloned().unwrap_or_default();
            if c == 0 && row.folder {
                text = format!("+ {text}");
            }
            let text = font::ellipsize(&text, PX, cw - 6, false);
            font::draw(frame, x + 4, y + 11, &text, PX, col, cw - 6, row.folder && c == 0);
        }
        hots.push((Hot::Row(i), r));
    }
    if v.table.rows.is_empty() && !v.table.empty.is_empty() {
        for (n, line) in wrap(&shown(&v.table.empty), t.2 - 20).iter().enumerate() {
            font::draw(frame, t.0 + 8, t.1 + ROW + 16 + n as i32 * 14, line, PX, mix(st.normal, st.normal_bg, 0.35), t.2 - 16, false);
        }
    }
    // Scrollbar.
    let sb = (t.0 + t.2 - 10, t.1 + ROW, 10, t.3 - ROW);
    frame.fill(sb.0, sb.1, sb.2, sb.3, argb(mix(st.normal_bg, skin.widgets.face, 0.25)));
    if v.max_top() > 0 {
        let th = (sb.3 * rows as i32 / v.table.rows.len() as i32).max(14);
        let ty = sb.1 + ((sb.3 - th) as f32 * v.table.top as f32 / v.max_top() as f32) as i32;
        bevel(frame, skin, (sb.0, ty, sb.2, th), v.pressed == Some(Hot::Scroll));
    }
    hots.push((Hot::Scroll, sb));

    // Buttons and status under the table.
    let (mut by, mut bx) = (t.1 + t.3 + 4, t.0);
    let widths = v.button_widths();
    let top = by;
    for (((id, label), w), (line, x)) in v.buttons.iter().zip(&widths).zip(flow(&widths, t.2, BUTTON_GAP)) {
        by = top + line * BUTTON_LINE;
        let r = (t.0 + x, by, *w, 17);
        button(frame, skin, r, label, v.pressed == Some(Hot::Button(id.clone())), true);
        hots.push((Hot::Button(id.clone()), r));
        bx = r.0 + r.2 + BUTTON_GAP;
    }
    let status = font::ellipsize(&shown(&v.status), PX, (t.0 + t.2 - bx - 4).max(0), false);
    let sw = font::measure(&status, PX, false);
    font::draw(frame, t.0 + t.2 - sw - 2, by + 13, &status, PX, st.normal, sw + 4, false);
    hots
}

/// Lays the settings form out without drawing it: its panel, its full
/// height, and where each heading starts (unscrolled).
fn form_layout(skin: &Skin, v: &View) -> Option<(R, i32, Vec<(String, i32)>)> {
    let items = v.form.as_ref()?;
    let (w, h) = v.size();
    let (ix, iy, iw, ih) = v.inner();
    let tb_x = ix + TREE_W + 6;
    let area = (tb_x, iy + 2, ix + iw - 2 - tb_x, ih - 4);
    let mut scratch = Frame::new(w, h);
    let mut marks = Vec::new();
    let total = form_marked(&mut scratch, skin, area, items, 0, &None, &mut Vec::new(), &mut marks);
    Some((area, total, marks))
}

/// Where a form's control is, unscrolled: its top, its height, and the panel's height.
pub fn form_place(skin: &Skin, v: &View, id: &str) -> Option<(i32, i32, i32)> {
    let (area, _, _) = form_layout(skin, v)?;
    let mut hots = Vec::new();
    // (As if the panel had room for all of it: only what's in view is listed.)
    form(&mut Frame::new(1, 1), skin, (area.0, area.1, area.2, i32::MAX / 2), v.form.as_ref()?, 0, &None, &mut hots);
    hots.iter().find(|(h, _)| *h == Hot::Form(id.to_owned())).map(|(_, r)| (r.1 - area.1, r.3, area.3))
}

/// The farthest a settings form can scroll (0 when it all fits).
pub fn max_form_scroll(skin: &Skin, v: &View) -> i32 {
    form_layout(skin, v).map(|(area, total, _)| (total - area.3).max(0)).unwrap_or(0)
}

/// How far to scroll a settings form so the heading starting with
/// `prefix` is at the top.
pub fn heading_scroll(skin: &Skin, v: &View, prefix: &str) -> Option<i32> {
    let (area, total, marks) = form_layout(skin, v)?;
    let y = marks.iter().find(|(t, _)| t.starts_with(prefix))?.1;
    Some(y.min((total - area.3).max(0)).max(0))
}

/// The first row for a pointer y on the scrollbar.
pub fn scroll_top_at(v: &View, y: i32) -> usize {
    let t = v.table_rect();
    let track = (t.3 - ROW).max(1);
    let p = ((y - t.1 - ROW) as f32 / track as f32).clamp(0.0, 1.0);
    (p * v.max_top() as f32).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forms_never_scroll_past_the_end() {
        let skin = Skin::default_skin();
        let mut v = View { width: MIN_WIDTH, height: MIN_HEIGHT, ..Default::default() };
        let mut items = Vec::new();
        for i in 0..30 {
            items.push(W::Heading(format!("Section {i}")));
            items.push(W::button(&format!("b{i}"), "Press"));
        }
        v.form = Some(items);
        let max = max_form_scroll(&skin, &v);
        assert!(max > 0);
        v.form_scroll = max + 5000;
        let mut f = Frame::new(1, 1);
        let hots = draw(&mut f, &skin, &v);
        assert!(hots.iter().any(|(h, _)| *h == Hot::Form("b29".into())), "the last button is in view");
        // The indicator stays inside the panel: nothing drawn below it.
        let (ix, iy, iw, ih) = v.inner();
        let bg = argb(skin.playlist.normal_bg);
        let below = (iy + ih + 1..MIN_HEIGHT as i32 - 14).flat_map(|y| (ix..ix + iw).map(move |x| (x, y))).filter(|(x, y)| f.pixels[(*y as u32 * f.width + *x as u32) as usize] == bg).count();
        assert_eq!(below, 0, "panel colour leaked under the panel");
        v.form = Some(vec![W::Heading("Short".into())]);
        assert_eq!(max_form_scroll(&skin, &v), 0);
    }

    /// Wherever Tab goes, a frame shows it, in light, dark and one-colour skins.
    #[test]
    fn the_focus_shows_in_every_skin() {
        let base = View { width: 560, height: 348, focused: true, keys: true, search_shown: true, back: true, buttons: vec![("play".into(), "Play".into())], ..Default::default() };
        let mut list = base.clone();
        list.tree = vec![TreeRow { label: "Audio".into(), selected: true, ..Default::default() }];
        list.table.columns = vec![("Title".into(), 1.0)];
        let mut set = base.clone();
        set.form = Some(vec![W::Field("name".into(), Field { focused: true, ..Default::default() }), W::button("ok", "OK"), W::Check { id: "c".into(), label: "On".into(), checked: true }]);
        let mut typing = list.clone();
        typing.search.focused = true;
        let at = |v: &View, h: Option<Hot>| View { focus: h, ..v.clone() };
        let views = [
            at(&list, None),
            typing,
            at(&list, Some(Hot::Tree(0))),
            at(&list, Some(Hot::Back)),
            at(&list, Some(Hot::Header(0))),
            at(&list, Some(Hot::Button("play".into()))),
            at(&set, None),
            at(&set, Some(Hot::Form("ok".into()))),
            at(&set, Some(Hot::Form("c".into()))),
        ];
        let mut skins = vec![Skin::default_skin(), Skin::modern_skin()];
        for (text, bg, face) in [([255; 3], [255; 3], [255; 3]), ([0; 3], [0; 3], [0; 3]), ([212, 208, 200], [10, 36, 106], [212, 208, 200]), ([128; 3], [128; 3], [128; 3]), ([255, 0, 0], [255, 255, 0], [255, 0, 0])] {
            let mut s = Skin::default_skin();
            (s.playlist.current, s.playlist.normal, s.playlist.normal_bg, s.playlist.selected_bg) = (text, text, bg, bg);
            (s.widgets.face, s.widgets.light, s.widgets.dark) = (face, face, face);
            skins.push(s);
        }
        for (n, skin) in skins.iter().enumerate() {
            for v in &views {
                let (mut with, mut without) = (Frame::new(1, 1), Frame::new(1, 1));
                let hots = draw(&mut with, skin, v);
                draw(&mut without, skin, &View { keys: false, ..v.clone() });
                let r = focus_rect(v, &hots).expect("somewhere");
                let rgb = |f: &Frame, x, y| { let p = f.get(x, y); [(p >> 16) as u8, (p >> 8) as u8, p as u8] };
                // All the way round: the frame stands out from what is just inside it, and is new.
                let (x1, y1) = (r.0 + r.2 - 1, r.1 + r.3 - 1);
                let across = (r.0 + 1..x1).flat_map(|x| [((x, r.1), (x, r.1 + 1)), ((x, y1), (x, y1 - 1))]);
                let down = (r.1 + 1..y1).flat_map(|y| [((r.0, y), (r.0 + 1, y)), ((x1, y), (x1 - 1, y))]);
                let round: Vec<_> = across.chain(down).collect();
                let seen = round.iter().filter(|(p, inside)| contrast(rgb(&with, p.0, p.1), rgb(&with, inside.0, inside.1)) >= 2.9 && rgb(&with, p.0, p.1) != rgb(&without, p.0, p.1)).count();
                assert!(seen * 3 > round.len() * 2, "skin {n}, {:?}: {seen} of {}", v.focus, round.len());
            }
        }
    }

    #[test]
    fn fields_edit() {
        let mut f = Field::new("Address");
        f.insert("nas:4533");
        f.move_caret(-5);
        f.insert("x");
        assert_eq!(f.value, "nasx:4533");
        f.backspace();
        f.end();
        f.backspace();
        assert_eq!(f.value, "nas:453");
    }

    #[test]
    fn draws_a_table_and_a_form() {
        let skin = Skin::default_skin();
        let mut v = View { width: 560, height: 348, focused: true, search_shown: true, ..Default::default() };
        v.tree = vec![
            TreeRow { label: "Local Media".into(), group: true, open: true, ..Default::default() },
            TreeRow { label: "Audio".into(), depth: 1, selected: true, ..Default::default() },
            TreeRow { label: "Internet Radio".into(), group: true, depth: 0, ..Default::default() },
        ];
        v.search.placeholder = "Search".into();
        v.table.columns = vec![("Artist".into(), 2.0), ("Title".into(), 3.0), ("Album".into(), 2.0), ("Length".into(), 0.8)];
        v.table.rows = (0..40).map(|i| Row { cells: vec![format!("Artist {i}"), format!("Song {i}"), "Album".into(), "3:25".into()], ..Default::default() }).collect();
        v.table.selected.insert(2);
        v.buttons = vec![("play".into(), "Play".into()), ("enqueue".into(), "Enqueue".into())];
        v.status = "40 items".into();
        let mut f = Frame::new(1, 1);
        let hots = draw(&mut f, &skin, &v);
        assert!(hots.iter().any(|(h, _)| *h == Hot::Row(0)));
        assert!(hots.iter().any(|(h, _)| *h == Hot::Button("play".into())));
        if let Ok(dir) = std::env::var("GAMP_SNAPSHOTS") {
            f.to_image().save(format!("{dir}/library.png")).unwrap();
        }
        v.form = Some(vec![
            W::Heading("Music folders".into()),
            W::Text("Add any folder, including network shares mounted in Finder.".into()),
            W::Item { id: "rm:0".into(), label: "/Volumes/music".into(), button: "Remove".into() },
            W::Row(vec![W::button("add", "Add folder…"), W::button("rescan", "Rescan")]),
            W::Heading("Media servers".into()),
            W::Row(vec![W::Field("url".into(), Field { placeholder: "http://nas:4533".into(), ..Default::default() }), W::Field("user".into(), Field { value: "me".into(), focused: true, caret: 2, ..Default::default() })]),
            W::Check { id: "insecure".into(), label: "Accept a self-signed certificate".into(), checked: true },
        ]);
        let hots = draw(&mut f, &skin, &v);
        assert!(hots.iter().any(|(h, _)| *h == Hot::Form("add".into())));
        assert!(hots.iter().any(|(h, _)| *h == Hot::Form("user".into())));
        if let Ok(dir) = std::env::var("GAMP_SNAPSHOTS") {
            f.to_image().save(format!("{dir}/library-form.png")).unwrap();
        }
    }
}
