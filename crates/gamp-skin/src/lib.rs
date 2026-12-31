// "And thou shalt make holy garments for Aaron thy brother for glory and for beauty." Exodus 28:2 (KJV)
//! Classic Winamp 2 skins (`.wsz`, a zip of bitmaps and text files) for
//! Gamp's native windows.
//!
//! A skin is a set of sprite sheets (MAIN.BMP, CBUTTONS.BMP, TEXT.BMP...)
//! plus colours (PLEDIT.TXT, VISCOLOR.TXT) and window shapes (REGION.TXT).
//! Sprites are named the way Webamp names them (`MAIN_PLAY_BUTTON`...);
//! their rectangles are the Winamp 2 skin format, in `sprites.json`
//! (taken from Webamp, MIT licence). Anything a skin leaves out comes from
//! Gamp's own default skin, as Winamp did with its base skin.

pub mod region;


use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

use image::RgbaImage;
use serde::Deserialize;

/// Gamp's own skin, "GAMP Classic" (made by `tools/skin-gen`).
pub static DEFAULT_SKIN: &[u8] = include_bytes!("../../../assets/skins/gamp-classic.wsz");
/// "GAMP Modern": the same windows, freshly drawn.
static MODERN_SKIN: &[u8] = include_bytes!("../../../assets/skins/gamp-modern.wsz");

/// The library's buttons, column headers and scroll bar. (Winamp skins say
/// nothing about them; Gamp's own can, in a `gamp.txt`.)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Widgets {
    pub face: [u8; 3],
    pub light: [u8; 3],
    pub dark: [u8; 3],
    pub ink: [u8; 3],
    pub ink_off: [u8; 3],
}

impl Default for Widgets {
    fn default() -> Self {
        Widgets { face: [196, 196, 208], light: [255, 255, 255], dark: [88, 88, 104], ink: [0, 0, 0], ink_off: [120, 120, 132] }
    }
}

fn parse_widgets(text: &str) -> Widgets {
    let mut w = Widgets::default();
    for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
        let Some(c) = parse_color(v) else { continue };
        match k.trim() {
            "Face" => w.face = c,
            "Light" => w.light = c,
            "Dark" => w.dark = c,
            "Ink" => w.ink = c,
            "InkOff" => w.ink_off = c,
            _ => {}
        }
    }
    w
}

#[derive(Deserialize, Clone, Copy, Debug)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Deserialize)]
struct SpriteDef {
    name: String,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
struct Table {
    sprites: HashMap<String, Vec<SpriteDef>>,
    font: HashMap<String, [u32; 2]>,
}

/// sprite name → (sheet, rect).
pub fn sprite_table() -> &'static HashMap<String, (&'static str, Rect)> {
    static T: OnceLock<HashMap<String, (&'static str, Rect)>> = OnceLock::new();
    T.get_or_init(|| {
        let t: Table = serde_json::from_str(include_str!("sprites.json")).expect("sprites.json");
        let mut out = HashMap::new();
        for (sheet, list) in t.sprites {
            let sheet: &'static str = Box::leak(sheet.into_boxed_str());
            for s in list {
                out.insert(s.name, (sheet, Rect { x: s.x, y: s.y, width: s.width, height: s.height }));
            }
        }
        // TEXT.BMP characters: 5×6 cells.
        for (ch, [row, col]) in t.font {
            if let Some(c) = ch.chars().next() {
                let rect = Rect { x: col * 5, y: row * 6, width: 5, height: 6 };
                // Letters are stored lower case; look them up in either case.
                for c in [c, c.to_ascii_uppercase()] {
                    out.entry(format!("CHARACTER_{}", c as u32)).or_insert(("TEXT", rect));
                }
            }
        }
        out
    })
}

/// The sheets a skin can have, and their file names.
pub const SHEETS: &[(&str, &str)] = &[
    ("MAIN", "main"),
    ("CBUTTONS", "cbuttons"),
    ("TITLEBAR", "titlebar"),
    ("TEXT", "text"),
    ("NUMBERS", "numbers"),
    ("NUMS_EX", "nums_ex"),
    ("PLAYPAUS", "playpaus"),
    ("MONOSTER", "monoster"),
    ("POSBAR", "posbar"),
    ("VOLUME", "volume"),
    ("BALANCE", "balance"),
    ("SHUFREP", "shufrep"),
    ("EQMAIN", "eqmain"),
    ("EQ_EX", "eq_ex"),
    ("PLEDIT", "pledit"),
    ("GEN", "gen"),
];

/// The playlist's colours and font, from PLEDIT.TXT.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistStyle {
    pub normal: [u8; 3],
    pub current: [u8; 3],
    pub normal_bg: [u8; 3],
    pub selected_bg: [u8; 3],
    pub font: String,
}

impl Default for PlaylistStyle {
    fn default() -> Self {
        PlaylistStyle { normal: [0, 255, 0], current: [255, 255, 255], normal_bg: [0, 0, 0], selected_bg: [0, 0, 198], font: "Arial".into() }
    }
}

pub struct Skin {
    pub name: String,
    sheets: HashMap<&'static str, RgbaImage>,
    pub playlist: PlaylistStyle,
    /// 24 colours: background, dots, 16 analyzer bar shades (top to
    /// bottom), 5 oscilloscope shades, peak dots.
    pub viscolors: Vec<[u8; 3]>,
    pub regions: region::Regions,
    pub widgets: Widgets,
}

fn parse_color(v: &str) -> Option<[u8; 3]> {
    let h = v.trim().trim_start_matches('#');
    let n = u32::from_str_radix(h.get(..6)?, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

pub fn parse_pledit(text: &str) -> PlaylistStyle {
    let mut s = PlaylistStyle::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k.trim().to_ascii_lowercase().as_str() {
            "normal" => s.normal = parse_color(v).unwrap_or(s.normal),
            "current" => s.current = parse_color(v).unwrap_or(s.current),
            "normalbg" => s.normal_bg = parse_color(v).unwrap_or(s.normal_bg),
            "selectedbg" => s.selected_bg = parse_color(v).unwrap_or(s.selected_bg),
            "font" => s.font = v.trim().to_owned(),
            _ => {}
        }
    }
    s
}

/// VISCOLOR.TXT: one "r,g,b" per line, comments after.
pub fn parse_viscolor(text: &str) -> Vec<[u8; 3]> {
    text.lines()
        .filter_map(|l| {
            let nums: Vec<u8> = l.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).take(3).filter_map(|p| p.parse::<u32>().ok().map(|n| n.min(255) as u8)).collect();
            (nums.len() == 3).then(|| [nums[0], nums[1], nums[2]])
        })
        .take(24)
        .collect()
}

/// The most a skin may unpack to, and a sheet's longest side: real ones are
/// a few MB and a few hundred pixels, and a small file can claim gigabytes.
const MAX_UNPACKED: u64 = 64 << 20;
const MAX_SIDE: u32 = 4096;
/// Pixels in all its sheets: a tiny picture file can be a huge empty picture.
const MAX_PIXELS: u64 = 16 << 20;

/// A BMP some old tool left a little short: the rest is black.
fn whole(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let word = |i: usize| data.get(i..i + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]).unsigned_abs() as u64);
    let need = (|| {
        let (from, w, h, bits, packed) = (word(10)?, word(18)?, word(22)?, word(28)? & 0xffff, word(30)?);
        (packed == 0 && w <= MAX_SIDE.into() && h <= MAX_SIDE.into() && bits <= 32).then(|| from.min(1 << 16) + (w * bits).div_ceil(32) * 4 * h)
    })();
    match need {
        Some(n) if data.starts_with(b"BM") && (data.len() as u64) < n => {
            let mut v = data.to_vec();
            v.resize(n as usize, 0);
            v.into()
        }
        _ => data.into(),
    }
}

fn picture(data: &[u8], left: &mut u64) -> anyhow::Result<RgbaImage> {
    let data = &*whole(data);
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?.into_dimensions()?;
    *left = left.checked_sub(u64::from(w) * u64::from(h)).ok_or_else(|| anyhow::anyhow!("too many pixels"))?;
    let mut r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(MAX_SIDE), Some(MAX_SIDE));
    r.limits(limits);
    Ok(r.decode()?.to_rgba8())
}

impl Skin {
    /// Gamp's own skin.
    pub fn default_skin() -> Skin {
        Skin::from_wsz_inner(DEFAULT_SKIN, None).expect("the built-in skin loads")
    }

    /// Gamp's newer look.
    pub fn modern_skin() -> Skin {
        Skin::from_wsz_inner(MODERN_SKIN, None).expect("the built-in skin loads")
    }

    /// A `.wsz` (or `.zip`) skin; what it lacks comes from `base`.
    pub fn from_wsz(bytes: &[u8], base: &Skin) -> anyhow::Result<Skin> {
        Skin::from_wsz_inner(bytes, Some(base))
    }

    fn from_wsz_inner(bytes: &[u8], base: Option<&Skin>) -> anyhow::Result<Skin> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        // Skins nest files in folders and use any case; match on the base name.
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        let mut left = MAX_UNPACKED;
        for i in 0..zip.len() {
            // One damaged file in it isn't the end of the skin.
            let Ok(mut f) = zip.by_index(i) else { continue };
            if f.is_dir() {
                continue;
            }
            let Ok(name) = f.name() else { continue };
            let name = name.rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
            let mut data = Vec::new();
            if let Err(e) = f.by_ref().take(left + 1).read_to_end(&mut data) {
                log::warn!("skin: {name}: {e}");
            }
            left = left.checked_sub(data.len() as u64).ok_or_else(|| anyhow::anyhow!("it's too big"))?;
            files.insert(name, data);
        }
        let (mut sheets, mut pixels) = (HashMap::new(), MAX_PIXELS);
        for (sheet, file) in SHEETS {
            let found = ["bmp", "png"].iter().find_map(|ext| files.get(&format!("{file}.{ext}")));
            if let Some(data) = found {
                match picture(data, &mut pixels) {
                    Ok(img) => {
                        sheets.insert(*sheet, img);
                    }
                    Err(e) => log::warn!("skin: can't read {file}: {e}"),
                }
            }
        }
        if sheets.is_empty() && !["pledit.txt", "viscolor.txt", "region.txt"].iter().any(|t| files.contains_key(*t)) {
            anyhow::bail!("there is no skin in it");
        }
        // Winamp's own fallbacks inside a skin.
        if !sheets.contains_key("BALANCE") {
            if let Some(v) = sheets.get("VOLUME").cloned() {
                sheets.insert("BALANCE", v);
            }
        }
        if let Some(base) = base {
            let own_digits = sheets.contains_key("NUMBERS");
            for (sheet, img) in &base.sheets {
                // The optional second set of digits would hide the skin's own.
                if *sheet == "NUMS_EX" && own_digits {
                    continue;
                }
                sheets.entry(sheet).or_insert_with(|| img.clone());
            }
        }
        let text = |name: &str| files.get(name).map(|b| String::from_utf8_lossy(b).into_owned());
        let playlist = text("pledit.txt").map(|t| parse_pledit(&t)).or_else(|| base.map(|b| b.playlist.clone())).unwrap_or_default();
        let mut viscolors = text("viscolor.txt").map(|t| parse_viscolor(&t)).unwrap_or_default();
        if viscolors.len() < 24 {
            let fallback = base.map(|b| b.viscolors.clone()).unwrap_or_else(default_viscolors);
            viscolors.extend_from_slice(&fallback[viscolors.len().min(fallback.len())..]);
        }
        let regions = text("region.txt").map(|t| region::parse(&t)).unwrap_or_default();
        let widgets = text("gamp.txt").map(|t| parse_widgets(&t)).unwrap_or_default();
        Ok(Skin { name: String::new(), sheets, playlist, viscolors, regions, widgets })
    }

    /// The generic windows' title letters (GEN.BMP rows 88 and 96): each
    /// letter's rectangle, found the way Winamp does, by the background
    /// colour columns between letters. `active` picks the focused row.
    pub fn gen_letter(&self, c: char, active: bool) -> Option<(&RgbaImage, Rect)> {
        let img = self.sheets.get("GEN")?;
        let y = if active { 88 } else { 96 };
        if img.height() < y + 7 {
            return None;
        }
        let index = (c.to_ascii_uppercase() as u32).checked_sub('A' as u32).filter(|i| *i < 26)?;
        let bg = img.get_pixel(0, y);
        let mut x = 1;
        for i in 0..=index {
            let mut end = x;
            while end < img.width() && img.get_pixel(end, y) != bg {
                end += 1;
            }
            if i == index {
                return (end > x).then_some((img, Rect { x, y, width: end - x, height: 7 }));
            }
            x = end + 1;
        }
        None
    }

    pub fn has(&self, sheet: &str) -> bool {
        self.sheets.contains_key(sheet)
    }

    pub fn sheet(&self, sheet: &str) -> Option<&RgbaImage> {
        self.sheets.get(sheet)
    }

    /// A sprite's sheet and rectangle, if this skin has it: as much as there
    /// is (some skins' sheets are a row or two smaller than the format says).
    pub fn sprite(&self, name: &str) -> Option<(&RgbaImage, Rect)> {
        let (sheet, rect) = sprite_table().get(name)?;
        let img = self.sheets.get(sheet)?;
        let part = Rect { width: rect.width.min(img.width().saturating_sub(rect.x)), height: rect.height.min(img.height().saturating_sub(rect.y)), ..*rect };
        (part.width > 0 && part.height > 0).then_some((img, part))
    }
}

/// Winamp's classic analyzer colours.
pub fn default_viscolors() -> Vec<[u8; 3]> {
    let mut v = vec![[0, 0, 0], [24, 33, 41]];
    let bars: [[u8; 3]; 16] = [
        [239, 49, 16], [206, 41, 16], [214, 90, 0], [214, 102, 0], [214, 115, 0], [198, 123, 8], [222, 165, 24], [214, 181, 33],
        [189, 222, 41], [148, 222, 33], [41, 206, 16], [50, 190, 16], [57, 181, 16], [49, 156, 8], [41, 148, 0], [24, 132, 8],
    ];
    v.extend_from_slice(&bars);
    v.extend_from_slice(&[[255, 255, 255], [214, 214, 222], [181, 189, 189], [160, 170, 175], [148, 156, 165], [150, 150, 150]]);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_the_main_sprites() {
        let t = sprite_table();
        let (sheet, r) = t["MAIN_PLAY_BUTTON"];
        assert_eq!(sheet, "CBUTTONS");
        assert_eq!((r.width, r.height), (23, 18));
        assert_eq!(t["MAIN_WINDOW_BACKGROUND"].1.width, 275);
        assert_eq!(t["CHARACTER_65"].1.width, 5); // "A"
        assert!(t.len() > 300);
    }

    #[test]
    fn reads_pledit_and_viscolor() {
        let p = parse_pledit("[Text]\nNormal=#00FF00\nCurrent=#FFFFFF\nNormalBG=#000000\nSelectedBG=#0000FF\nFont=Arial");
        assert_eq!(p.selected_bg, [0, 0, 255]);
        assert_eq!(p.font, "Arial");
        let v = parse_viscolor("0,0,0, // color 0 = black\n24,33,41 // grid\n");
        assert_eq!(v, vec![[0, 0, 0], [24, 33, 41]]);
    }

    #[test]
    fn a_colour_with_odd_letters_is_passed_over() {
        // Old skins are Windows text: one letter there becomes three bytes here.
        let text = String::from_utf8_lossy(b"Normal=#00FF0\xe9\nCurrent=\xe9\xe9\xe9\nSelectedBG=#0000FF").into_owned();
        let p = parse_pledit(&text);
        assert_eq!((p.normal, p.selected_bg), (PlaylistStyle::default().normal, [0, 0, 255]));
    }

    #[test]
    fn a_skin_that_unpacks_to_too_much_is_refused() {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..5 {
            z.start_file(format!("{i}.txt"), zip::write::SimpleFileOptions::default()).unwrap();
            for _ in 0..30 {
                std::io::Write::write_all(&mut z, &vec![0u8; 1 << 20]).unwrap();
            }
        }
        let wsz = z.finish().unwrap().into_inner();
        assert!(wsz.len() < 1 << 20);
        assert!(Skin::from_wsz(&wsz, &Skin::default_skin()).is_err());
    }

    #[test]
    fn the_default_skin_is_complete() {
        let s = Skin::default_skin();
        for (sheet, _) in SHEETS {
            assert!(s.has(sheet), "missing {sheet}");
        }
        assert_eq!(s.viscolors.len(), 24);
        let (_, a) = s.gen_letter('A', true).expect("GEN letters");
        assert_eq!((a.x, a.y, a.height), (1, 88, 7));
        assert!(s.gen_letter('Z', false).is_some());
        for name in ["MAIN_WINDOW_BACKGROUND", "MAIN_PLAY_BUTTON", "MAIN_VOLUME_THUMB", "EQ_WINDOW_BACKGROUND", "PLAYLIST_TOP_TILE", "GEN_TOP_LEFT", "CHARACTER_65", "DIGIT_0"] {
            assert!(s.sprite(name).is_some(), "missing sprite {name}");
        }
    }

    #[test]
    fn a_skin_shows_its_own_digits() {
        let skin = |file: &str| {
            let mut bmp = std::io::Cursor::new(Vec::new());
            RgbaImage::new(99, 13).write_to(&mut bmp, image::ImageFormat::Png).unwrap();
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            z.start_file(file, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, bmp.get_ref()).unwrap();
            Skin::from_wsz_inner(z.finish().unwrap().get_ref(), Some(&Skin::default_skin())).unwrap()
        };
        // The default skin's second set must not hide them.
        assert!(!skin("numbers.png").has("NUMS_EX"));
        assert!(skin("main.png").has("NUMS_EX"));
    }
}
