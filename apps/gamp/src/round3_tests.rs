//! Faults found in the third round of reading (December 31, 2026), each by the test that showed it.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gamp_audio::OutputKind;
use gamp_core::sources::{Item as LItem, Listing};

use super::*;
use crate::backend::Reply;
use crate::library::Page;

/// Every test ends by itself: after this long it has failed.
fn limit(f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(150)) {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("not done in 150 s"),
        _ => {
            if let Err(e) = t.join() {
                std::panic::resume_unwind(e);
            }
        }
    }
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-round3-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wav(path: &Path, secs: u32) -> PathBuf {
    let (rate, n) = (8000u32, 8000 * secs * 2);
    let mut b = [&b"RIFF"[..], &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
    b.resize(44 + n as usize, 0);
    std::fs::write(path, b).unwrap();
    path.to_path_buf()
}

fn app(d: &Path) -> App {
    let mut a = App::new(OutputKind::Null, None).unwrap();
    a.data_dir = d.join("data");
    std::fs::create_dir_all(&a.data_dir).unwrap();
    a
}

/// Ticks until `ok`, for at most 20 s; whether it came.
fn until(app: &mut App, ok: impl Fn(&App) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        app.tick();
        if ok(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn ticks(app: &mut App, ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        app.tick();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn click(app: &mut App, k: Kind, x: i32, y: i32) {
    app.redraw(k);
    app.win_mut(k).unwrap().cursor = (x, y);
    app.press(k, None);
    app.release(k, None);
}

fn row(i: i32) -> i32 {
    23 + plw::ROW * i + 4
}

fn titles(app: &App) -> Vec<String> {
    app.playlist.entries.iter().map(|e| e.title.clone()).collect()
}

fn rem_button(app: &App) -> (i32, i32) {
    let (w, h) = app.pl.size();
    (plw::Menu::Remove.x(w as i32) + 8, h as i32 - 21)
}

fn show(app: &mut App, sid: &str, node: &str, items: Vec<LItem>) -> String {
    let page = Page::List { sid: sid.into(), node: node.into(), title: node.into() };
    app.lib.cache.insert(page.key(), Listing::of(items));
    app.lib_open(page.clone(), true);
    app.redraw(Kind::Library);
    page.key()
}

fn song(i: usize) -> LItem {
    LItem { url: Some(format!("/media/local/{i}")), ..LItem::track(format!("id{i}"), format!("Song {i:03}")).by(format!("Band {}", i % 7)) }
}

fn length_playing(app: &mut App) -> f64 {
    assert!(until(app, |a| a.main.state == PlayState::Playing && a.player.status().format.is_some()));
    app.player.status().format.and_then(|f| f.duration).unwrap_or(0.0).round()
}

#[test]
fn a_click_on_rem_removes_the_selected_song() {
    limit(|| {
        let d = dir("rem");
        let mut app = app(&d);
        let files = ["a", "b", "c"].map(|n| wav(&d.join(format!("{n}.wav")), 20)).to_vec();
        app.open_files(files, true);
        assert!(until(&mut app, |a| a.main.state == PlayState::Playing));
        click(&mut app, Kind::Playlist, 60, row(1));
        assert_eq!(app.pl.selected, BTreeSet::from([1]));
        let (x, y) = rem_button(&app);
        click(&mut app, Kind::Playlist, x, y);
        ticks(&mut app, 200);
        assert_eq!(titles(&app), ["a", "c"], "REM was clicked with b selected");
    });
}

#[test]
fn a_click_on_rem_leaves_songs_whose_drive_is_away() {
    limit(|| {
        let d = dir("rem-away");
        let mut app = app(&d);
        let a = Entry::read(&wav(&d.join("a.wav"), 20));
        let away = |n: &str| Entry { path: PathBuf::from(format!("/Volumes/Not There/{n}.mp3")), title: n.into(), ..Default::default() };
        app.playlist.set(vec![a, away("x"), away("y"), away("z")]);
        app.sync_playlist();
        click(&mut app, Kind::Playlist, 60, row(0));
        let (x, y) = rem_button(&app);
        click(&mut app, Kind::Playlist, x, y);
        ticks(&mut app, 200);
        assert_eq!(titles(&app), ["x", "y", "z"], "REM was clicked with a selected");
    });
}

#[test]
fn play_after_clear_and_enqueue_plays_the_new_song() {
    limit(|| {
        let d = dir("clear-play");
        let mut app = app(&d);
        app.open_files(vec![wav(&d.join("old.wav"), 30)], true);
        assert_eq!(length_playing(&mut app), 30.0);
        app.menu_action("pl:clear", None);
        ticks(&mut app, 300);
        let new = Entry::read(&wav(&d.join("new.wav"), 40));
        app.lib_sent(vec![new], true); // the library's Enqueue
        ticks(&mut app, 300);
        assert_eq!(titles(&app), ["new"]);
        app.menu_action("play:play", None);
        assert_eq!(length_playing(&mut app), 40.0, "the list has only new.wav (40 s)");
    });
}

#[test]
fn play_after_stop_and_remove_plays_what_is_in_the_list() {
    limit(|| {
        let d = dir("stop-remove");
        let mut app = app(&d);
        app.open_files(vec![wav(&d.join("a.wav"), 30), wav(&d.join("b.wav"), 40)], true);
        assert_eq!(length_playing(&mut app), 30.0);
        app.menu_action("play:stop", None);
        assert!(until(&mut app, |a| a.main.state == PlayState::Stopped));
        app.pl.selected = BTreeSet::from([0]);
        app.menu_action("pl:remove", None);
        ticks(&mut app, 200);
        assert_eq!(titles(&app), ["b"]);
        app.menu_action("play:play", None);
        assert_eq!(length_playing(&mut app), 40.0, "the list has only b.wav (40 s)");
    });
}

#[test]
fn after_clear_and_undo_play_goes_on_to_the_next_song() {
    limit(|| {
        let d = dir("undo-play");
        let mut app = app(&d);
        app.open_files(vec![wav(&d.join("a.wav"), 2), wav(&d.join("b.wav"), 40)], true);
        assert!(until(&mut app, |a| a.main.state == PlayState::Playing));
        app.menu_action("pl:clear", None);
        ticks(&mut app, 300);
        app.menu_action("pl:undo", None);
        ticks(&mut app, 200);
        assert_eq!(titles(&app), ["a", "b"]);
        app.menu_action("play:play", None);
        assert!(until(&mut app, |a| a.main.state == PlayState::Playing));
        let on = until(&mut app, |a| a.player.status().format.and_then(|f| f.duration).is_some_and(|x| x > 30.0));
        assert!(on, "a.wav (2 s) ended and b.wav never came: {:?}, row {}", app.main.state, app.playlist.current);
    });
}

#[test]
fn undo_does_not_lose_songs_added_since() {
    limit(|| {
        let d = dir("undo-added");
        let mut app = app(&d);
        app.open_files(["a", "b", "c"].map(|n| wav(&d.join(format!("{n}.wav")), 20)).to_vec(), true);
        assert!(until(&mut app, |a| a.main.state == PlayState::Playing));
        app.pl.selected = BTreeSet::from([1]);
        app.menu_action("pl:remove", None);
        app.open_files(vec![wav(&d.join("new.wav"), 20)], false);
        assert_eq!(titles(&app), ["a", "c", "new"]);
        app.menu_action("pl:undo", None);
        let first = titles(&app);
        app.menu_action("pl:undo", None);
        let second = titles(&app);
        // Either undo takes back only the adding, or b comes back beside new.
        let good = first == ["a", "c"] || first.contains(&"new".to_owned());
        assert!(good, "one undo after adding new: {first:?}, another: {second:?}");
    });
}

#[test]
fn removing_a_favorite_leaves_the_list_where_it_was() {
    limit(|| {
        let d = dir("favorites");
        let mut app = app(&d);
        let key = show(&mut app, "favorites", "favorites", (0..200).map(song).collect());
        app.lib.view.table.top = 120;
        app.lib_reply(Reply::Message("Removed from Favorites".into()));
        app.lib_reply(Reply::Listing { key, result: Ok(Listing::of((0..200).filter(|i| *i != 125).map(song).collect())) });
        assert_eq!(app.lib.items.len(), 199);
        assert_eq!(app.lib.view.table.top, 120, "the row it was at");
    });
}

#[test]
fn a_finished_scan_leaves_the_typed_search() {
    limit(|| {
        let d = dir("scan");
        let mut app = app(&d);
        let key = show(&mut app, "local", "audio", (0..200).map(song).collect());
        app.lib_focus(Some("search".into()));
        for c in "song 1".chars() {
            app.key(Kind::Library, &Key::Character(c.to_string().into()), Some(&c.to_string()));
        }
        assert_eq!(app.lib.items.len(), 100);
        // The scan started a while ago is done; its list comes.
        app.lib_reply(Reply::Scan(gamp_core::library::Status::default()));
        app.lib_reply(Reply::Listing { key, result: Ok(Listing::of((0..200).map(song).collect())) });
        assert_eq!((app.lib.view.search.value.as_str(), app.lib.items.len()), ("song 1", 100));
    });
}

/// Heard to the end a second time: its place must be gone after a restart too.
#[test]
fn a_mix_heard_to_the_end_twice_begins_at_its_start() {
    let dir = std::env::temp_dir().join(format!("gamp-round3-places-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut begins = Vec::new();
    for _ in 0..3 {
        // Gamp opens; the mix (an hour) is played to its end; Gamp closes.
        let mut p = crate::longform::Places::load(&dir);
        begins.push(p.place("/mix.mp3"));
        for at in [1000.0, 2000.0, 3565.0] {
            p.remember("/mix.mp3", at);
            p.save();
        }
        p.finished("/mix.mp3");
        p.save();
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(begins, [None, None, None], "where it began each time, of 3600 s");
}
