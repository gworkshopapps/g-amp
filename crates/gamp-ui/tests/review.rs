//! Faults found by reading (December 30, 2026), each by the test that showed it.
use gamp_skin::Skin;
use gamp_ui::frame::Frame;
use gamp_ui::library_window::{self as lw, Field, Row, Table, View};
use gamp_ui::{font, info_window, jump_window, lang, main_window as mw, menu, playlist_window as pw};
use std::time::Instant;

fn zip1(name: &[u8], data: &[u8]) -> Vec<u8> {
    let (n, s) = ((name.len() as u16).to_le_bytes(), (data.len() as u32).to_le_bytes());
    let mid = [&[0u8; 4][..], &s, &s, &n, &[0, 0]].concat();
    let mut out = [&b"PK\x03\x04\x0a\0\0\0\0\0\0\0\0\0"[..], &mid, name, data].concat();
    let at = out.len() as u32;
    let cd = [&b"PK\x01\x02\x14\0\x0a\0\0\0\0\0\0\0\0\0"[..], &mid, &[0; 6], &[0; 4], &0u32.to_le_bytes(), name].concat();
    out.extend(&cd);
    out.extend([&b"PK\x05\x06\0\0\0\0\x01\0\x01\0"[..], &(cd.len() as u32).to_le_bytes(), &at.to_le_bytes(), &[0, 0]].concat());
    out
}

fn bmp(w: i32, h: i32) -> Vec<u8> {
    let mut b = b"BM\0\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0".to_vec();
    b.extend(w.to_le_bytes());
    b.extend(h.to_le_bytes());
    b.extend(b"\x01\0\x18\0");
    b.extend([0; 24]);
    b.resize(54 + ((w * 3 + 3) / 4 * 4 * h) as usize, 200);
    b
}

#[test]
fn a_main_picture_one_row_short_still_shows() {
    let base = Skin::default_skin();
    let shown = |h: i32| {
        let s = Skin::from_wsz(&zip1(b"main.bmp", &bmp(275, h)), &base).unwrap();
        let mut f = Frame::new(1, 1);
        mw::draw(&mut f, &s, &mw::View::default());
        f.get(5, 112)
    };
    assert_eq!(shown(116), 0xFFC8_C8C8, "whole picture");
    assert_eq!(shown(115), 0xFFC8_C8C8, "115 rows: the window is black");
}

#[test]
fn a_volume_picture_a_little_short_still_shows() {
    let base = Skin::default_skin();
    let shown = |h: i32| {
        let s = Skin::from_wsz(&zip1(b"volume.bmp", &bmp(68, h)), &base).unwrap();
        let mut f = Frame::new(1, 1);
        mw::draw(&mut f, &s, &mw::View { volume: 0.0, ..Default::default() });
        f.get(170, 60)
    };
    assert_eq!(shown(433), 0xFFC8_C8C8);
    assert_eq!(shown(418), 0xFFC8_C8C8, "418 rows: no volume bar at all");
}

#[test]
fn a_long_address_shows_where_the_caret_is() {
    let skin = Skin::default_skin();
    let ink = |n: usize| {
        let mut f = Frame::new(300, 20);
        let value = "a".repeat(n);
        lw::field(&mut f, &skin, (0, 0, 300, 19), &Field { value, focused: true, caret: n, ..Default::default() });
        let bg = f.get(2, 2);
        (4..280).filter(|x| (3..16).any(|y| f.get(*x, y) != bg)).count()
    };
    assert!(ink(500) > 200, "500 letters: {}", ink(500));
    assert!(ink(900) > 200, "900 letters: only {} columns with ink (500 letters: {})", ink(900), ink(500));
}

#[test]
fn a_long_folder_name_ends_in_dots() {
    let skin = Skin::default_skin();
    font::watch_cuts();
    let (mut cut, mut all) = (Vec::new(), 0);
    for name in ["The Rolling Stones - Forty Licks (Remastered Limited Edition)", "Beethoven: Complete Piano Sonatas and Bagatelles, Brendel", "Various Artists - Hundred Best Folk Songs of Ireland", "Queen - The Platinum Collection: Greatest Hits I, II & III"] {
        for width in (400..800).step_by(25) {
            let v = View { width, height: 348, table: Table { columns: vec![("Title".into(), 1.0), ("Album".into(), 1.0)], rows: vec![Row { cells: vec![name.into()], folder: true, ..Default::default() }], ..Default::default() }, ..Default::default() };
            lw::draw(&mut Frame::new(1, 1), &skin, &v);
            all += 1;
            cut.extend(font::take_cuts());
        }
    }
    assert!(cut.is_empty(), "{} of {all} cut off, e.g. {:?}", cut.len(), cut[0]);
}

#[test]
fn the_shaded_playlist_shows_the_whole_length_of_an_hour_long_track() {
    let skin = Skin::default_skin();
    let draw = |len: &str| {
        let mut f = Frame::new(1, 1);
        let v = pw::View { width: 275, height: 116, shade: true, current: Some(0), tracks: vec![pw::Track { title: "Mix".into(), length: len.into() }], ..Default::default() };
        pw::draw(&mut f, &skin, &v);
        f.pixels
    };
    assert!(draw("3:25") != draw("3:26"));
    assert!(draw("1:23:45") != draw("1:23:46"), "1:23:45 and 1:23:46 look the same: the last digit isn't drawn");
}

fn blank_in_display(chars: &str) -> String {
    let skin = Skin::default_skin();
    let one = |c: char| {
        let mut f = Frame::new(30, 6);
        f.text(&skin, &c.to_uppercase().collect::<String>(), 0, 0, 30, 0);
        let mut e = Frame::new(30, 6);
        e.text(&skin, &" ".repeat(c.to_uppercase().count()), 0, 0, 30, 0);
        f.pixels == e.pixels
    };
    chars.chars().filter(|c| one(*c)).collect()
}

#[test]
fn accented_latin_titles_show_in_the_display() {
    let b = blank_in_display("éñüÅ" /* these do */);
    assert_eq!(b, "");
    let b = blank_in_display("šČžŘěůťďňőűșțøæœāēīūģķļņėų");
    assert_eq!(b, "", "blank in the main window's title");
}

#[test]
fn ordinary_punctuation_shows_in_the_display() {
    let b = blank_in_display("’‘“”–—;|~`·×");
    assert_eq!(b, "", "blank in the main window's title");
}

#[test]
fn titles_in_other_scripts_show_in_the_display() {
    let b = blank_in_display("КиноΜίκης夜に駆ける방탄소년단");
    assert_eq!(b, "", "blank in the main window's title");
}

/// Gamp's own messages, in the languages the display uses.
#[test]
fn own_messages_have_letters_in_the_display() {
    let mut bad = std::collections::BTreeSet::new();
    for (i, (code, _)) in lang::LANGS.iter().enumerate().skip(1) {
        if matches!(*code, "ja" | "ko" | "zh-CN") { continue }
        for (k, v) in lang::table(i) {
            if k.chars().any(char::is_lowercase) || k.len() < 4 { continue }
            let b = blank_in_display(&v.replace([' ', '\u{a0}', '\u{202f}', '\n'], ""));
            if !b.is_empty() { bad.insert(format!("{code}: {b} in {v}")); }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn characters_nobody_sees_are_not_drawn_as_boxes() {
    let ink = |s: &str| {
        let mut f = Frame::new(200, 20);
        font::draw(&mut f, 2, 14, s, 11.0, [255; 3], 190, false);
        f.pixels.iter().filter(|p| **p != 0xFF00_0000).count()
    };
    let bad: Vec<String> = "\u{fe0f}\u{200b}\u{200d}\u{200e}\u{200f}\u{feff}\u{2060}\u{ad}\u{202a}\u{2069}".chars().filter(|c| ink(&c.to_string()) > 0).map(|c| format!("U+{:04X}", c as u32)).collect();
    assert!(bad.is_empty(), "drawn: {bad:?}; \"\u{2764}\u{fe0f}\" has {} lit pixels, \"\u{2764}\" {}", ink("\u{2764}\u{fe0f}"), ink("\u{2764}"));
}

#[test]
fn file_info_is_not_cut_in_any_language() {
    let skin = Skin::default_skin();
    let mut cut = std::collections::BTreeSet::new();
    font::watch_cuts();
    for (code, _) in lang::LANGS {
        lang::set(code);
        let f = ["Title", "Artist", "Album", "Year", "Track", "Genre", "Comment"].map(|l| (l.to_string(), Field::new(""))).to_vec();
        for fields in [f, vec![]] {
            let v = info_window::View { heading: "1. A".into(), fields, rows: ["Format", "Size", "Length", "Source"].map(|l| (l.to_string(), "x".to_string())).to_vec(), place: "/a/b".into(), ..Default::default() };
            info_window::draw(&mut Frame::new(1, 1), &skin, &v);
        }
        jump_window::draw(&mut Frame::new(1, 1), &skin, &jump_window::View { status: lang::tf("{} of {}", &[&12000, &12000]), ..Default::default() });
        for upd in [false, true] {
            for shade in [false, true] {
                mw::draw(&mut Frame::new(1, 1), &skin, &mw::View { update: upd, shade, ..Default::default() });
            }
        }
        cut.extend(font::take_cuts().into_iter().map(|t| format!("{code}: {t}")));
    }
    lang::set("en");
    assert!(cut.is_empty(), "{cut:#?}");
}

#[test]
fn braces_in_a_name_stay_in_the_name() {
    assert_eq!(lang::fill("COULDN'T WRITE {}: {}", &[&"{}.html", &"disk full"]), "COULDN'T WRITE {}.html: disk full");
}

#[test]
fn a_title_of_stacked_accents_does_not_hold_up_file_info() {
    let t = Instant::now();
    lw::wrap(&("e".to_owned() + &"\u{301}".repeat(20_000) + &"W".repeat(60)), 280);
    let took = t.elapsed();
    let t = Instant::now();
    lw::wrap(&"eW".repeat(10_000), 280);
    assert!(took.as_millis() < 3000, "{took:?} (as many plain letters: {:?})", t.elapsed());
}

#[test]
fn a_click_under_the_last_row_is_not_a_hidden_track() {
    let mut bad = Vec::new();
    for step in 0..12 {
        let v = pw::View { width: 275, height: 116 + 29 * step, tracks: vec![pw::Track::default(); 100], ..Default::default() };
        let last = v.visible_rows() - 1;
        for y in 20..v.height as i32 - 38 {
            if matches!(pw::hit(&v, 60, y), Some(pw::Control::Track(i)) if i > last) {
                bad.push((v.height, y));
            }
        }
    }
    assert!(bad.is_empty(), "{} places, e.g. (height, y) {:?}", bad.len(), &bad[..3]);
}

/// Every window, in odd sizes and scales, with odd text: no panic.
#[test]
fn odd_sizes_and_texts_draw() {
    let skins = [Skin::default_skin(), Skin::modern_skin()];
    let long = "W".repeat(5000);
    let texts = ["", " ", "\u{0}\n\t", "e\u{301}\u{301}", "👩‍👩‍👧", "שלום عليكم", "한국어 日本語", "ß", "ŉ", "ﬃ", long.as_str()];
    for skin in &skins {
        for k in 1..=4 {
            let mut f = Frame::new(1, 1);
            f.set_scale(k);
            for t in texts {
                for (w, h) in [(0, 0), (275, 116), (276, 117), (1999, 131)] {
                    let mut v = pw::View { width: w, height: h, tracks: vec![pw::Track { title: t.into(), length: t.chars().take(9).collect() }; 7], current: Some(9), top: 3, running: t.into(), mini_time: t.into(), ..Default::default() };
                    pw::draw(&mut f, skin, &v);
                    v.shade = true;
                    v.current = Some(0);
                    pw::draw(&mut f, skin, &v);
                    for x in [-9, 0, 14, 274, 5000] { for y in [-9, 0, 19, 20, 115, 5000] { pw::hit(&v, x, y); pw::scroll_top_at(&v, y); mw::hit(x, y, false); mw::hit(x, y, true); } }
                    let l = View { width: w, height: h, crumb: t.into(), status: t.into(), back: true, search_shown: true, search: Field { value: t.into(), composing: t.into(), caret: 3, focused: true, ..Default::default() }, buttons: vec![(t.into(), t.into()); 3], table: Table { columns: vec![(t.into(), 0.0), (t.into(), 1.0)], rows: vec![Row { cells: vec![t.into()], folder: true, ..Default::default() }; 30], empty: t.into(), top: 40, ..Default::default() }, ..Default::default() };
                    lw::draw(&mut f, skin, &l);
                }
                for shade in [false, true] {
                    mw::draw(&mut f, skin, &mw::View { state: mw::PlayState::Playing, title: t.into(), scroll: i32::MAX, elapsed: f64::NAN, duration: Some(0.0), shade, volume: 1.0, balance: -1.0, kbps: Some(u32::MAX), khz: Some(u32::MAX), show_remaining: true, wave: vec![f32::NAN; 3], vis_mode: gamp_ui::vis::VisMode::Oscilloscope, ..Default::default() });
                }
                let long_items = [menu::Item::action("a", t).shortcut(t), menu::Item::submenu(t, vec![])];
                menu::draw(&mut f, skin, &long_items, Some(1));
                info_window::draw(&mut f, skin, &info_window::View { heading: t.into(), place: t.into(), rows: vec![(t.into(), t.into())], fields: vec![(t.into(), Field::new(t)); 30], status: t.into(), ..Default::default() });
            }
        }
    }
}
