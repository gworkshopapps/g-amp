//! A look at the fixes of the second round (December 30, 2026): what they missed or broke.
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gamp_audio::OutputKind;

use super::*;
use crate::session::Session;
use crate::update::{Msg, Release};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-fix2-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn app_in(data: &std::path::Path) -> App {
    let mut a = App::new(OutputKind::Null, None).unwrap();
    a.data_dir = data.to_path_buf();
    a
}

fn row(n: &str) -> Entry {
    Entry { path: format!("/m/{n}.mp3").into(), title: n.into(), duration: Some(4000.0), ..Default::default() }
}

fn saved(data: &std::path::Path) -> Session {
    serde_json::from_slice(&std::fs::read(data.join("session.json")).unwrap()).unwrap()
}

fn due(a: &mut App) {
    a.last_save = Instant::now().checked_sub(Duration::from_secs(11)).unwrap();
    a.save_tick();
}

/// What save_changes compares: the list as JSON. With windows (a test has none), snapshot()
/// puts them into a new HashMap each time.
#[test]
fn the_same_windows_are_the_same_to_the_save() {
    let snap = || {
        let mut windows = std::collections::BTreeMap::new();
        for k in ["main", "equalizer", "playlist", "library", "gdrop"] {
            windows.insert(k.to_owned(), (1, 2, true));
        }
        serde_json::to_vec(&Session { windows, ..Default::default() }).unwrap()
    };
    let first = snap();
    let other = (0..100).filter(|_| snap() != first).count();
    assert_eq!(other, 0, "of 100 looks at the same five windows so many said: changed, write everything");
}

/// A big folder dropped on the player: its rows come seconds after the drop, with no click.
#[test]
fn rows_that_came_late_are_kept_within_ten_seconds() {
    let d = dir("late");
    let mut a = app_in(&d);
    a.playlist.set(vec![row("one")]);
    due(&mut a);
    a.put_entries(vec![row("two"), row("three")], false);
    due(&mut a);
    assert_eq!(saved(&d).tracks.len(), 3, "rows on the disk 10 s after they came; a crash now loses the rest");
}

/// Gamp 0.3.60 opened in between (it knows no place.json), and listened on to 3000 s.
#[test]
fn the_place_an_older_gamp_left_counts() {
    let d = dir("older");
    let mut a = app_in(&d);
    a.playlist.set(vec![row("book")]);
    a.heard = Some((0, "/m/book.mp3".into(), None, 100.0));
    a.save_session();
    let mut s = saved(&d);
    assert_eq!(s.position, 100.0);
    s.position = 3000.0;
    std::thread::sleep(Duration::from_millis(1100));
    std::fs::write(d.join("session.json"), serde_json::to_vec_pretty(&s).unwrap()).unwrap();
    let mut again = app_in(&d);
    again.load_session();
    assert_eq!(again.resume.as_ref().map(|r| r.3), Some(3000.0), "where the newer Gamp goes on");
}

fn fifo(d: &std::path::Path, name: &str) -> PathBuf {
    let f = d.join(name);
    assert!(std::process::Command::new("mkfifo").arg(&f).status().unwrap().success());
    f
}

/// The skin is on a drive that is slow to wake; Gamp is closed (or saves) before it is read.
#[test]
fn a_skin_still_loading_is_not_forgotten() {
    let d = dir("skin");
    let f = fifo(&d, "mine.wsz");
    std::fs::write(d.join("session.json"), serde_json::to_vec(&Session { skin: Some(f.clone()), ..Default::default() }).unwrap()).unwrap();
    let mut a = app_in(&d);
    a.load_session();
    a.save_session();
    let kept = saved(&d).skin;
    let _ = std::fs::OpenOptions::new().write(true).open(&f);
    assert_eq!(kept, Some(f), "the skin in the saved session");
}

/// A preset from a slow drive, then another picked from the menu: the later choice stays.
#[test]
fn the_preset_chosen_last_stays() {
    let d = dir("preset");
    let f = fifo(&d, "slow.eqf");
    let mut a = app_in(&d);
    a.open_files(vec![f.clone()], true);
    a.menu_action("preset:Rock", None);
    let rock = a.eq.bands;
    let slow = eqf::write(&eqf::Preset { name: "Slow".into(), preamp: 0.0, bands: [-12.0; 10] });
    std::fs::write(&f, slow).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !a.jobs.is_empty() && Instant::now() < end {
        a.jobs_tick();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(a.jobs.is_empty());
    assert_eq!(a.eq.bands, rock, "Rock was chosen after the slow one");
}

/// `gamp --update`, and the release has no file for this computer (yet).
#[test]
#[ignore = "alone: it changes PATH"]
fn gamp_update_without_a_file_leaves_no_second_gamp() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("update");
    std::fs::write(d.join("open"), "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(d.join("open"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let was = std::env::var("PATH").unwrap();
    unsafe { std::env::set_var("PATH", format!("{}:{was}", d.display())) };
    let mut a = app_in(&d);
    a.update_now = true;
    let r = Release { version: "9.0.0".into(), page: "about:blank".into(), asset: None, sha256: String::new(), notes: String::new(), urgent: false };
    let (tx, rx) = mpsc::channel();
    a.update_rx = Some(rx);
    tx.send(Msg::Checked(Ok(Some(r)), true)).unwrap();
    a.update_poll();
    unsafe { std::env::set_var("PATH", was) };
    println!("said: {:?}", a.main.message);
    assert!(a.quit, "stays open as a second Gamp");
}

/// The first start had no room for the old data; Gamp was used once, closed, opened again.
#[test]
fn the_old_playlist_and_skins_come_along_at_the_second_start() {
    let root = dir("adopt");
    let (old, new) = (root.join("rocks.winamphub.player"), root.join("co.fillinthe.gamp"));
    std::fs::create_dir_all(old.join("skins")).unwrap();
    std::fs::write(old.join("skins/old.wsz"), "x").unwrap();
    let mut a = app_in(&old);
    a.playlist.set(vec![row("one"), row("two")]);
    a.save_session();
    std::fs::write(root.join("co.fillinthe.new"), "in the way").unwrap(); // the copy can't be made
    gamp_core::adopt_old_data(&new);
    assert!(!new.exists());
    let first = app_in(&new);
    first.save_session(); // closing it, nothing done
    std::fs::create_dir_all(new.join("skins")).unwrap(); // a skin was opened meanwhile
    std::fs::write(new.join("skins/new.wsz"), "x").unwrap();
    std::fs::remove_file(root.join("co.fillinthe.new")).unwrap(); // room again
    gamp_core::adopt_old_data(&new);
    let left = root.join("co.fillinthe.again").exists();
    let got = (saved(&new).tracks.len(), new.join("skins/old.wsz").exists());
    assert_eq!(got, (2, true), "rows of the old playlist, the old skin; tried again at the next start: {left}");
}

/// A bit of a song, Stop; the next day (here 8 s later) it is played from its start.
#[test]
#[ignore = "alone, with HTTPS_PROXY=http://127.0.0.1:18999"]
fn a_song_stopped_early_and_played_later_has_the_later_time() {
    assert_eq!(std::env::var("HTTPS_PROXY").as_deref(), Ok("http://127.0.0.1:18999"));
    let d = dir("later");
    let mut s = crate::social::Social::new(&d);
    s.accounts.listenbrainz = Some(("token".into(), "ann".into()));
    s.save();
    let e = Entry { artist: "Band".into(), duration: Some(31.0), ..row("Song") };
    let mut play = |secs: u32| {
        for i in 0..secs {
            s.tick(&e, f64::from(i), Some(31.0), true);
            std::thread::sleep(Duration::from_secs(1));
        }
        s.tick(&e, f64::from(secs), Some(31.0), true);
    };
    play(8);
    drop(play);
    s.tick(&e, 0.0, Some(31.0), false); // Stop
    std::thread::sleep(Duration::from_secs(8));
    s.tick(&e, 0.0, Some(31.0), false);
    let begun = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    for i in 0..18 {
        s.tick(&e, f64::from(i), Some(31.0), true);
        std::thread::sleep(Duration::from_secs(1));
    }
    let q: Vec<serde_json::Value> = serde_json::from_slice(&std::fs::read(d.join("scrobble-queue.json")).unwrap()).unwrap();
    let at = q[0]["at"].as_i64().unwrap();
    assert!(at >= begun - 1, "played at {begun}, passed on as {at}: {} s before, when it was stopped the first time", begun - at);
}

/// Settings that can't be saved: said, and again a minute later, until they can be.
#[test]
fn a_save_that_keeps_failing_is_said_again() {
    let d = dir("cant-save");
    let mut a = app_in(&d);
    let good = std::mem::replace(&mut a.data_dir, d.join("file/in-the-way"));
    std::fs::write(d.join("file"), b"x").unwrap();
    let mut said = |a: &mut App| {
        a.main.message = None;
        a.changed();
        a.save_due = Some(Instant::now());
        a.save_tick();
        a.main.message.take().is_some_and(|m| m.contains("SAVE"))
    };
    assert!(said(&mut a));
    assert!(!said(&mut a), "not every time");
    a.save_failed = Instant::now().checked_sub(Duration::from_secs(61));
    assert!(said(&mut a), "again after a minute");
    a.main.message = None;
    (a.message_until, a.save_due) = (None, None);
    a.stirred = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
    assert!(a.busy(), "left alone, Gamp would sleep and never try again");
    // An update would close Gamp, and with it what can't be saved.
    let got = d.join("got");
    std::fs::create_dir_all(&got).unwrap();
    std::fs::write(got.join("new"), b"x").unwrap();
    a.update_apply(&got.join("new"), &serde_json::from_str(r#"{"version":"9.9.9","page":""}"#).unwrap());
    assert!(!a.quit && a.main.message.take().is_some_and(|m| m.contains("SAVE")) && !got.exists());
    a.data_dir = good;
    assert!(!said(&mut a));
    assert!(a.save_failed.is_none());
}

/// Closing then: asked first (here nobody could be asked, so it closes), and only a yes closes it.
#[test]
fn closing_with_unsaved_settings_waits_for_a_yes() {
    use crate::dialog::{Answer, Ask};
    let d = dir("unsaved");
    let mut a = app_in(&d);
    let no = || Answer { ask: Ask::Unsaved, paths: Vec::new(), yes: false };
    a.answered(no());
    assert!(!a.quit);
    a.answered(Answer { yes: true, ..no() });
    assert!(a.quit);
    a.quit = false;
    a.answered(Answer { ask: Ask::Unasked(Box::new(Ask::Unsaved)), ..no() });
    assert!(a.quit, "nothing to ask with: Gamp could never be closed");
    a.quit = false;
    a.close();
    assert!(a.quit && d.join("session.json").exists());
}
