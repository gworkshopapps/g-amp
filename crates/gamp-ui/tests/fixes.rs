//! A second look at the fixes of December 30, 2026: what they missed or broke.
use gamp_skin::Skin;
use gamp_ui::frame::Frame;
use gamp_ui::{eq_window as eq, font, info_window, jump_window, library_window as lw, main_window as mw, playlist_window as pw};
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

/// Every picture of a skin at odd sizes, every window drawn.
#[test]
fn pictures_of_any_size() {
    let base = Skin::default_skin();
    for file in ["main", "titlebar", "cbuttons", "numbers", "nums_ex", "playpaus", "monoster", "posbar", "shufrep", "text", "volume", "balance", "eqmain", "eq_ex", "pledit", "gen"] {
        for (w, h) in [(1, 1), (3, 500), (500, 3), (100, 1), (40, 40), (116, 295), (116, 300), (128, 43), (139, 72), (150, 60), (151, 10), (249, 5), (275, 115), (280, 186)] {
            let s = Skin::from_wsz(&zip1(format!("{file}.bmp").as_bytes(), &bmp(w, h)), &base).unwrap();
            for k in [1, 2] {
                let mut f = Frame::new(1, 1);
                f.set_scale(k);
                for shade in [false, true] {
                    mw::draw(&mut f, &s, &mw::View { shade, title: "Кино 夜 abc".into(), elapsed: 4000.0, state: mw::PlayState::Playing, ..Default::default() });
                    eq::draw(&mut f, &s, &eq::View { shade, ..Default::default() });
                    pw::draw(&mut f, &s, &pw::View { width: 275, height: 232, shade, ..Default::default() });
                }
                lw::draw(&mut f, &s, &lw::View { width: 400, height: 232, ..Default::default() });
                info_window::draw(&mut f, &s, &info_window::View::default());
                jump_window::draw(&mut f, &s, &jump_window::View::default());
            }
        }
    }
}

/// A letter from Gamp's own font is whole in its place, not cut at its right edge.
#[test]
fn letters_in_the_display_are_whole() {
    let skin = Skin::default_skin();
    let mut cut = Vec::new();
    for k in [1u32, 2] {
        for c in "ЖШЩЮМФЫабвΩΨ夜駆明方탄년".to_uppercase().chars() {
            let mut whole = Frame::new(1, 1);
            whole.resize_scaled(20, 12, k);
            whole.fill(0, 0, 20, 12, 0xFF00_0000);
            // (As `Frame::other_letter` draws it.)
            let wide = font::measure(&c.to_string(), 65.0, false) as f32 / 10.0;
            let most = if c >= '\u{2e80}' { 5.4 } else { 6.0 };
            let px = if wide > 5.0 { most * 5.0 / wide } else { 6.5 };
            font::draw(&mut whole, 5 + ((5.0 - wide) / 2.0).max(0.0) as i32, 8, &c.to_string(), px, [255, 255, 255], 14, false);
            let k = k as i32;
            let lit = |x0: i32, x1: i32, y0: i32, y1: i32| (y0 * k..y1 * k).map(|y| (x0 * k..x1 * k).filter(|x| whole.pixels[(y * 20 * k + x) as usize] & 0xFF > 90).count()).sum::<usize>();
            let (all, inside) = (lit(0, 20, 0, 12), lit(5, 10, 2, 8));
            // (Korean and Japanese are taller than the display's six rows: a hair is lost at the bottom.)
            if inside * 100 < all * if c >= '\u{2e80}' { 75 } else { 90 } {
                cut.push(format!("{c} at {k}: {}% of it shows", inside * 100 / all.max(1)));
            }
        }
    }
    let mut f = Frame::new(1, 1);
    f.resize_scaled(154, 40, 4);
    for (i, t) in ["1. КИНО - ГРУППА КРОВИ ЖШЩ", "2. 夜に駆ける - YOASOBI", "3. 방탄소년단 - 봄날", "4. ΜΊΚΗΣ ΘΕΟΔΩΡΆΚΗΣ", "5. LOVE ❤️ 🎵 ABC"].iter().enumerate() {
        f.text(&skin, t, 0, i as i32 * 8, 154, 0);
    }
    if let Ok(p) = std::env::var("FX2_PIC") {
        f.to_image().save(format!("{p}-4x.png")).unwrap();
        let mut g = Frame::new(154, 40);
        for (i, t) in ["1. КИНО - ГРУППА КРОВИ ЖШЩ", "2. 夜に駆ける - YOASOBI", "3. 방탄소년단 - 봄날", "4. ΜΊΚΗΣ ΘΕΟΔΩΡΆΚΗΣ", "5. LOVE ❤️ 🎵 ABC"].iter().enumerate() {
            g.text(&skin, t, 0, i as i32 * 8, 154, 0);
        }
        let i = g.to_image();
        image::imageops::resize(&i, 616, 160, image::imageops::FilterType::Nearest).save(format!("{p}-1x.png")).unwrap();
    }
    assert!(cut.is_empty(), "{cut:#?}");
}

/// The cost of a title in another script, each frame.
#[test]
fn a_japanese_title_costs_little() {
    let skin = Skin::default_skin();
    let cost = |title: &str, k: u32| {
        let mut f = Frame::new(1, 1);
        f.set_scale(k);
        let v = mw::View { title: title.into(), ..Default::default() };
        mw::draw(&mut f, &skin, &v);
        let t = Instant::now();
        for _ in 0..50 {
            mw::draw(&mut f, &skin, &v);
        }
        t.elapsed() / 50
    };
    let all: Vec<_> = [1, 2, 3].map(|k| (k, cost(&"A".repeat(60), k), cost(&"夜".repeat(60), k))).to_vec();
    println!("{all:?}");
    assert!(all.iter().all(|(_, a, j)| *j < *a * 3 + std::time::Duration::from_millis(3)), "{all:?}");
}
