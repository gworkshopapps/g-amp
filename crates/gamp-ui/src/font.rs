//! TrueType text for the playlist and library (Liberation Sans: Arial's
//! metrics, open licence), with a glyph cache. Letters it lacks (Japanese,
//! Chinese, Korean…) come from a font the system already has, read glyph by
//! glyph (ab_glyph), so the 20+ MB font costs no more memory than its file.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use fontdue::{Font, FontSettings};

use crate::frame::Frame;

static REGULAR: &[u8] = include_bytes!("../../../assets/fonts/LiberationSans-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../../../assets/fonts/LiberationSans-Bold.ttf");

fn fonts() -> &'static [Font; 2] {
    static F: OnceLock<[Font; 2]> = OnceLock::new();
    F.get_or_init(|| {
        [
            Font::from_bytes(REGULAR, FontSettings::default()).expect("regular font"),
            Font::from_bytes(BOLD, FontSettings::default()).expect("bold font"),
        ]
    })
}

/// The system's font for the letters Liberation Sans lacks, if it has one.
fn fallback() -> Option<&'static ab_glyph::FontVec> {
    static F: OnceLock<Option<ab_glyph::FontVec>> = OnceLock::new();
    F.get_or_init(|| {
        const PATHS: &[&str] = &[
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "C:\\Windows\\Fonts\\msyh.ttc",
            "C:\\Windows\\Fonts\\YuGothM.ttc",
            "C:\\Windows\\Fonts\\msgothic.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
            "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
        ];
        PATHS.iter().find_map(|p| ab_glyph::FontVec::try_from_vec_and_index(std::fs::read(p).ok()?, 0).ok())
    })
    .as_ref()
}

/// Korean, where the font above has none (Windows keeps it in its own font).
fn hangul() -> Option<&'static ab_glyph::FontVec> {
    static F: OnceLock<Option<ab_glyph::FontVec>> = OnceLock::new();
    F.get_or_init(|| {
        const PATHS: &[&str] = &["C:\\Windows\\Fonts\\malgun.ttf", "/System/Library/Fonts/AppleSDGothicNeo.ttc", "/usr/share/fonts/truetype/nanum/NanumGothic.ttf"];
        PATHS.iter().find_map(|p| ab_glyph::FontVec::try_from_vec_and_index(std::fs::read(p).ok()?, 0).ok())
    })
    .as_ref()
}

/// Whether Liberation Sans lacks `c` and the system font has it.
fn borrowed(c: char) -> Option<&'static ab_glyph::FontVec> {
    use ab_glyph::Font as _;
    if c.is_ascii() || fonts()[0].lookup_glyph_index(c) != 0 {
        return None;
    }
    let has = |f: &&ab_glyph::FontVec| f.glyph_id(c).0 != 0;
    fallback().filter(has).or_else(|| if ('\u{1100}'..='\u{11ff}').contains(&c) || ('\u{3130}'..='\u{318f}').contains(&c) || ('\u{ac00}'..='\u{d7a3}').contains(&c) { hangul().filter(has) } else { None })
}

/// `c` from the system font, as fontdue would give it: `px` is the em size.
fn borrowed_glyph(f: &ab_glyph::FontVec, c: char, px: f32) -> Glyph {
    use ab_glyph::{Font as _, ScaleFont as _};
    let scale = px * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0);
    let id = f.glyph_id(c);
    let advance = f.as_scaled(scale).h_advance(id);
    let mut m = fontdue::Metrics { advance_width: advance, ..Default::default() };
    let Some(o) = f.outline_glyph(id.with_scale_and_position(scale, ab_glyph::point(0.0, 0.0))) else { return (m, Vec::new()) };
    let b = o.px_bounds();
    (m.width, m.height, m.xmin, m.ymin) = (b.width() as usize, b.height() as usize, b.min.x as i32, -(b.max.y as i32));
    let mut bitmap = vec![0u8; m.width * m.height];
    o.draw(|x, y, cov| {
        if let Some(p) = bitmap.get_mut(y as usize * m.width + x as usize) {
            *p = (cov.clamp(0.0, 1.0) * 255.0) as u8;
        }
    });
    (m, bitmap)
}

type Glyph = (fontdue::Metrics, Vec<u8>);

fn cache() -> &'static Mutex<HashMap<(char, u32, bool), Glyph>> {
    static C: OnceLock<Mutex<HashMap<(char, u32, bool), Glyph>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Letters no font here has (no system font in a browser): asked for once,
/// for the page to draw with the browser's fonts and hand back (`provide`).
fn missing() -> &'static Mutex<(HashSet<(char, u32, bool)>, Vec<(char, f32, bool)>)> {
    static M: OnceLock<Mutex<(HashSet<(char, u32, bool)>, Vec<(char, f32, bool)>)>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// The letters asked for since the last call: (letter, px, bold).
pub fn take_missing() -> Vec<(char, f32, bool)> {
    std::mem::take(&mut missing().lock().unwrap().1)
}

/// A letter drawn elsewhere: its advance, its box (left of the pen, bottom
/// above the baseline, width, height) and coverage, a row at a time.
#[allow(clippy::too_many_arguments)]
pub fn provide(c: char, px: f32, bold: bool, advance: f32, xmin: i32, ymin: i32, width: usize, height: usize, coverage: Vec<u8>) {
    let m = fontdue::Metrics { advance_width: advance, xmin, ymin, width, height, ..Default::default() };
    cache().lock().unwrap().insert((c, (px * 4.0) as u32, bold), (m, coverage));
}

/// Whether Liberation Sans lacks `c`.
fn foreign(c: char) -> bool {
    !c.is_ascii() && fonts()[0].lookup_glyph_index(c) == 0
}

/// Marks nobody is meant to see: joiners, directions, which picture of a letter.
fn unseen(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0100}'..='\u{e01ef}')
}

fn glyph(c: char, px: f32, bold: bool) -> Glyph {
    if unseen(c) {
        return Default::default();
    }
    let key = (c, (px * 4.0) as u32, bold);
    let mut cache = cache().lock().unwrap();
    if let Some(g) = cache.get(&key) {
        return g.clone();
    }
    let g = match borrowed(c) {
        Some(f) => borrowed_glyph(f, c, px),
        None if foreign(c) && fallback().is_none() => {
            // Ask for it, and show the empty box meanwhile (not kept: the real one may come).
            let mut m = missing().lock().unwrap();
            if m.0.insert(key) {
                m.1.push((c, px, bold));
            }
            return fonts()[bold as usize].rasterize(c, px);
        }
        None => fonts()[bold as usize].rasterize(c, px),
    };
    cache.insert(key, g.clone());
    g
}

/// Width of `text` at `px` pixels.
pub fn measure(text: &str, px: f32, bold: bool) -> i32 {
    text.chars().map(|c| advance(c, px, bold)).sum::<f32>().round() as i32
}

fn advance(c: char, px: f32, bold: bool) -> f32 {
    if unseen(c) {
        return 0.0;
    }
    match foreign(c) {
        true => glyph(c, px, bold).0.advance_width,
        false => fonts()[bold as usize].metrics(c, px).advance_width,
    }
}

/// How much of `text` (in bytes) fits `max_w` with `more` pixels behind it.
/// It looks no further than that: a title can be thousands of letters long.
pub(crate) fn fitting(text: &str, px: f32, max_w: i32, bold: bool, more: f32) -> usize {
    let mut w = more;
    for (i, c) in text.char_indices() {
        w += advance(c, px, bold);
        if w.round() as i32 > max_w {
            return i;
        }
    }
    text.len()
}

/// Whether `text` fits `max_w`.
pub fn fits(text: &str, px: f32, max_w: i32, bold: bool) -> bool {
    fitting(text, px, max_w, bold, 0.0) == text.len()
}

#[inline]
fn blend(dst: u32, color: [u8; 3], a: u8) -> u32 {
    let a = a as u32;
    let mix = |d: u32, c: u8| (d * (255 - a) + c as u32 * a) / 255;
    let (r, g, b) = ((dst >> 16) & 0xFF, (dst >> 8) & 0xFF, dst & 0xFF);
    0xFF00_0000 | mix(r, color[0]) << 16 | mix(g, color[1]) << 8 | mix(b, color[2])
}

thread_local! {
    /// Texts that didn't fit where they were drawn (when somebody asks: see `watch_cuts`).
    static CUTS: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

/// From now on this thread notes every text that is cut off (for the self-test).
pub fn watch_cuts() {
    CUTS.with(|c| *c.borrow_mut() = Some(Vec::new()));
}

/// The texts cut off since the last call.
pub fn take_cuts() -> Vec<String> {
    CUTS.with(|c| c.borrow_mut().as_mut().map(std::mem::take).unwrap_or_default())
}

/// Draws `text` with its baseline at `y`, clipped to `[x, x + max_w)`.
/// Returns the width drawn.
/// All in layout pixels; on a frame of scale `k` the letters are drawn
/// `k`× as big from the outlines, not enlarged.
pub fn draw(frame: &mut Frame, x: i32, y: i32, text: &str, px: f32, color: [u8; 3], max_w: i32, bold: bool) -> i32 {
    let k = frame.scale.max(1) as i32;
    let (x, y, max_w, px) = (x * k, y * k, max_w * k, px * k as f32);
    let mut pen = x as f32;
    let limit = x + max_w;
    for c in text.chars() {
        let (m, bitmap) = glyph(c, px, bold);
        let gx = pen.round() as i32 + m.xmin;
        let gy = y - m.height as i32 - m.ymin;
        if m.width > 0 && gx + m.width as i32 > limit.min(frame.width as i32) {
            CUTS.with(|cuts| {
                if let Some(cuts) = cuts.borrow_mut().as_mut() {
                    cuts.push(text.to_owned());
                }
            });
        }
        if gx + m.width as i32 > limit {
            break;
        }
        for row in 0..m.height {
            for col in 0..m.width {
                let a = bitmap[row * m.width + col];
                if a == 0 {
                    continue;
                }
                let (px_, py) = (gx + col as i32, gy + row as i32);
                if px_ < x || px_ >= limit || px_ < 0 || py < 0 || px_ as u32 >= frame.width || py as u32 >= frame.height {
                    continue;
                }
                let i = (py as u32 * frame.width + px_ as u32) as usize;
                frame.pixels[i] = blend(frame.pixels[i], color, a);
            }
        }
        pen += m.advance_width;
    }
    ((pen - x as f32) / k as f32).round() as i32
}

/// `text` shortened with "…" to fit `max_w`.
pub fn ellipsize(text: &str, px: f32, max_w: i32, bold: bool) -> String {
    if fits(text, px, max_w, bold) {
        return text.to_owned();
    }
    format!("{}…", &text[..fitting(text, px, max_w, bold, advance('…', px, bold))])
}

#[cfg(test)]
mod tests {
    /// A title of a hundred thousand letters is cut as fast as a short one, and as before.
    #[test]
    fn a_long_title_is_cut_at_once() {
        let long = "Ab cW".repeat(20_000);
        let t = std::time::Instant::now();
        let cut = super::ellipsize(&long, 9.0, 200, false);
        crate::library_window::wrap(&long.replace(' ', ""), 300);
        assert!(t.elapsed().as_secs() < 3, "{:?}", t.elapsed());
        let next = format!("{}…", &long[..cut.len() - '…'.len_utf8() + 1]);
        assert!(super::measure(&cut, 9.0, false) <= 200 && super::measure(&next, 9.0, false) > 200, "{cut}");
        assert_eq!(super::ellipsize("Short", 9.0, 200, false), "Short");
    }

    /// Polish, Turkish and Dutch are written with the font Gamp carries.
    #[test]
    fn the_built_in_font_has_the_latin_languages_letters() {
        for c in "ĄąĆćĘęŁłŃńÓóŚśŹźŻżÇçĞğİıÖöŞşÜüËëÏï".chars() {
            assert!(!super::foreign(c), "{c}");
        }
    }
}
