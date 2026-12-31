//! Faults found by reading (December 30, 2026), each by the test that showed it.
use super::*;
use std::sync::atomic::Ordering;
use gamp_ui::library_window::{Hot, Row, TreeRow};

fn app() -> App {
    App::new(OutputKind::Null, None).unwrap()
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-review-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// G-Drop's full-screen button is the same picture at 200% as at 100%.
#[test]
fn the_full_screen_button_looks_the_same_at_every_size() {
    let button = |size: f64| {
        let mut app = app();
        app.size = size;
        app.redraw(Kind::Vis);
        let (w, f) = (app.drop.width as i32, &app.win(Kind::Vis).unwrap().frame);
        (3..12).map(|y| (w - 22..w - 13).map(|x| f.get(x, y) & 0xFF_FFFF).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let one = button(1.0);
    for size in [1.5, 2.0, 3.0] {
        let now = button(size);
        let off = one.iter().flatten().zip(now.iter().flatten()).filter(|(a, b)| a != b).count();
        assert_eq!(off, 0, "at {}%: {off} of 81 points differ; middle row {:06x?} instead of {:06x?}", size * 100.0, now[4], one[4]);
    }
}

/// Full screen has the screen's shape, not the small window's.
#[test]
fn full_screen_g_drop_is_not_stretched() {
    let mut app = app();
    (app.drop.width, app.drop.height) = (275, 580);
    app.redraw(Kind::Vis);
    app.drop_fullscreen(true);
    app.win_mut(Kind::Vis).unwrap().screen_px = Some((1920, 1080));
    app.redraw(Kind::Vis);
    let (w, h) = app.drop.engine.size();
    let (is, want) = (w as f32 / h as f32, 1920.0 / 1080.0);
    assert!((is / want - 1.0).abs() < 0.05, "drawn {w}x{h} ({is:.2}:1) and pulled over a {want:.2}:1 screen");
}

fn drag_corner(app: &mut App, k: Kind, size: (u32, u32), by: (f64, f64)) {
    app.redraw(k);
    let start = app.win(k).unwrap().global_cursor();
    app.resize = Some(Resize { start, size, dir: (1, 1), ..Default::default() });
    app.cursor_moved(k, start.0 + by.0, start.1 + by.1, None);
    app.resize = None;
    app.redraw(k);
}

/// Scrolled to the end and then made taller: the first rows come into view.
#[test]
fn a_taller_library_fills_up() {
    let mut app = app();
    app.redraw(Kind::Library);
    app.lib.view.form = None;
    app.lib.view.table.columns = vec![("Title".into(), 1.0)];
    app.lib.view.table.rows = (0..20).map(|i| Row { cells: vec![format!("Song {i}")], ..Default::default() }).collect();
    app.lib.view.tree = (0..18).map(|i| TreeRow { label: format!("Source {i}"), ..Default::default() }).collect();
    (app.lib.view.width, app.lib.view.height) = (400, 232);
    app.lib.view.table.top = app.lib.view.max_top();
    app.lib.view.tree_top = 18 - app.lib.view.tree_rows();
    drag_corner(&mut app, Kind::Library, (400, 232), (0.0, 400.0));
    let shown = |f: fn(&Hot) -> bool| app.lib.hots.iter().filter(|(h, _)| f(h)).count();
    let (rows, tree) = (shown(|h| matches!(h, Hot::Row(_))), shown(|h| matches!(h, Hot::Tree(_))));
    assert_eq!((rows, tree), (20, 18), "room for {} rows and {} sources, no scroll bar (max {}), first row shown {}", app.lib.view.visible_rows(), app.lib.view.tree_rows(), app.lib.view.max_top(), app.lib.view.table.top);
}

#[test]
fn a_taller_g_drop_list_fills_up() {
    let mut app = app();
    app.redraw(Kind::Vis);
    app.drop_find(true);
    // Scrolled to the end, as the wheel does.
    app.drop.top = app.drop.matches.len() - (app.drop.height as usize - 51 - 4) / 15;
    let size = (app.drop.width, app.drop.height);
    drag_corner(&mut app, Kind::Vis, size, (0.0, 600.0));
    let rows = app.drop.hots.iter().filter(|(h, _)| matches!(h, Hot::Row(_))).count();
    let room = (app.drop.height as i32 - 51 - 4) / 15;
    assert!(rows as i32 >= room - 1, "{rows} rows where {room} fit, of {}", app.drop.matches.len());
}

/// A person with many skins opens the Skins menu.
#[test]
fn a_menu_of_a_thousand_skins_opens_at_once() {
    let mut took = Vec::new();
    for n in [250, 500, 1000] {
        let items: Vec<Item> = (0..n).map(|i| Item::action(format!("skin:{i}"), format!("Winamp Skin Number {i}"))).collect();
        let t = Instant::now();
        fit_menu(items, 900);
        took.push((n, t.elapsed()));
    }
    println!("{took:?}");
    assert!(took[2].1 < Duration::from_millis(500), "{took:?}");
}

#[test]
fn every_preset_said_to_be_added_is_kept() {
    let mut app = app();
    app.data_dir = dir("eqf");
    let q1 = app.data_dir.join("lib.q1");
    // The name field holds 256 letters; a Russian name in the old Windows letters.
    let mut data = b"Winamp EQ library file v1.1\x1a!--".to_vec();
    for name in [&[b'A'; 256][..], &[0xCF; 90][..], b"Fine"] {
        let mut n = name.to_vec();
        n.resize(257, 0);
        data.extend(n);
        data.extend([20; 11]);
    }
    std::fs::write(&q1, data).unwrap();
    app.open_files(vec![q1], true);
    let kept = eqf::saved(&app.data_dir.join("presets")).len();
    assert_eq!(kept, 3, "Gamp says {:?}", app.main.message);
}

#[test]
fn a_big_preset_library_does_not_hold_the_window() {
    let mut app = app();
    app.data_dir = dir("q1");
    let q1 = app.data_dir.join("lib.q1");
    let mut data = b"Winamp EQ library file v1.1\x1a!--".to_vec();
    for i in 0..300 {
        let mut n = format!("Preset {i}").into_bytes();
        n.resize(257, 0);
        data.extend(n);
        data.extend([20; 11]);
    }
    std::fs::write(&q1, data).unwrap();
    let t = Instant::now();
    app.open_files(vec![q1], true);
    assert!(t.elapsed() < Duration::from_secs(1), "300 presets (80 KB): the window stood still for {:?}", t.elapsed());
}

/// Any .zip dropped on the player is tried as a skin.
#[test]
fn a_big_zip_dropped_by_mistake_is_not_read_into_memory() {
    let rss = || String::from_utf8(std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().unwrap().stdout).unwrap().trim().parse::<u64>().unwrap() / 1024;
    let mut app = app();
    let zip = dir("zip").join("Backup.zip");
    std::fs::File::create(&zip).unwrap().set_len(1 << 30).unwrap();
    let (before, top) = (rss(), std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)));
    let (t2, stop) = (top.clone(), std::sync::Arc::new(()));
    let live = std::sync::Arc::downgrade(&stop);
    let watch = std::thread::spawn(move || while live.strong_count() > 0 { t2.fetch_max(rss(), Ordering::Relaxed); std::thread::sleep(Duration::from_millis(20)); });
    let t = Instant::now();
    app.open_files(vec![zip.clone()], true);
    let took = t.elapsed();
    drop(stop);
    watch.join().unwrap();
    let _ = std::fs::remove_file(zip);
    let peak = top.load(Ordering::Relaxed);
    assert!(peak < before + 300, "a 1 GB .zip: memory went from {before} to {peak} MB, the window stood still for {took:?}");
}

/// The docked player dragged to a screen of another scale (Windows, Linux): the
/// system makes each window twice as big; they still stand under each other.
#[test]
fn docked_windows_stay_together_on_a_screen_of_another_scale() {
    let mut app = app();
    for k in [Kind::Main, Kind::Eq, Kind::Playlist] {
        app.redraw(k);
    }
    app.wins.get_mut(&Kind::Library).unwrap().show(false);
    app.wins.get_mut(&Kind::Vis).unwrap().show(false);
    let screens = vec![Rect { x: 0, y: 0, w: 1920, h: 1080 }, Rect { x: 1920, y: 0, w: 3840, h: 2160 }];
    let (m, e) = (app.rect(Kind::Main).unwrap(), app.rect(Kind::Eq).unwrap());
    app.wins.get_mut(&Kind::Main).unwrap().move_to(2000, 100);
    app.wins.get_mut(&Kind::Eq).unwrap().move_to(2000, 100 + m.h);
    app.wins.get_mut(&Kind::Playlist).unwrap().move_to(2000, 100 + m.h + e.h);
    app.redock(screens.clone());
    // What winit does on ScaleFactorChanged; Gamp's answer to it is `mark` (main.rs).
    for k in [Kind::Main, Kind::Eq, Kind::Playlist] {
        let w = app.wins.get_mut(&k).unwrap();
        w.frame.set_scale(2);
        w.screen_scale = Some(2.0);
        app.mark(k);
    }
    for _ in 0..3 {
        app.redock(screens.clone());
    }
    let (m, e, p) = (app.rect(Kind::Main).unwrap(), app.rect(Kind::Eq).unwrap(), app.rect(Kind::Playlist).unwrap());
    assert_eq!((e.y, p.y), (m.bottom(), e.bottom()), "player {}..{}, equalizer from {}, playlist from {}", m.y, m.bottom(), e.y, p.y);
}

/// `gamp --selftest` (in the README) leaves the person's own playlist and settings alone.
/// Run by hand with HOME an empty folder, no WINAMP_DATA, and no network but this computer.
#[test]
#[ignore]
fn the_self_test_leaves_your_own_session_alone() {
    assert!(std::env::var_os("WINAMP_DATA").is_none() && std::env::var("HOME").unwrap().contains("gamp-review-home"));
    let own = data_dir();
    std::fs::create_dir_all(&own).unwrap();
    let mine = r#"{"tracks":[{"path":"/Users/me/Music/My Song.mp3","title":"My Song"}],"volume":0.31,"preamp":-3.0,"size":1.5}"#;
    std::fs::write(own.join("session.json"), mine).unwrap();
    let done = crate::selftest::run();
    println!("self-test: {done:?}");
    let now = std::fs::read_to_string(own.join("session.json")).unwrap();
    let skins: Vec<_> = std::fs::read_dir(own.join("skins")).into_iter().flatten().flatten().map(|e| e.file_name()).collect();
    assert!(now.contains("My Song"), "self-test: {done:?}; session.json has {} bytes, My Song is gone; skins left behind: {skins:?}; it now lists {:?}", now.len(), serde_json::from_str::<serde_json::Value>(&now).unwrap()["tracks"][0]["path"]);
}
