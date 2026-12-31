//! Faults found by reading (December 30, 2026), each by the test that showed it.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gamp_audio::OutputKind;
use gamp_core::sources::Item;

use crate::app::{App, Kind};
use crate::dialog::{Answer, Ask};
use crate::playlist::Entry;

fn app() -> App {
    App::new(OutputKind::Null, None).unwrap()
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-review-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wav(path: &std::path::Path, secs: u32) {
    let (rate, n) = (22050u32, secs * 22050 * 2);
    let mut b = [&b"RIFF"[..], &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
    b.resize(b.len() + n as usize, 7);
    std::fs::write(path, b).unwrap();
}

/// Runs `f` with a file on a "drive" that doesn't answer (a pipe nobody writes to).
/// Whether it came back within twenty seconds.
fn comes_back(name: &str, f: impl FnOnce(PathBuf) + Send + 'static) -> bool {
    let d = dir(name);
    let fifo = d.join("stuck.mp3");
    assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let (tx, rx) = std::sync::mpsc::channel();
    let p = fifo.clone();
    std::thread::spawn(move || {
        f(p);
        let _ = tx.send(());
    });
    let ok = rx.recv_timeout(Duration::from_secs(20)).is_ok();
    if !ok {
        let _ = std::fs::OpenOptions::new().write(true).open(&fifo);
    }
    let _ = std::fs::remove_dir_all(&d);
    ok
}

#[test]
fn file_info_on_a_drive_that_does_not_answer() {
    let ok = comes_back("info", |p| {
        let mut a = app();
        a.playlist.set(vec![Entry { path: p, title: "stuck".into(), ..Default::default() }]);
        a.info_show(Some(0));
    });
    assert!(ok, "File info was not back in 20 s: the window thread waits in open() of the song");
}

#[test]
fn reread_on_a_drive_that_does_not_answer() {
    let ok = comes_back("reread", |p| {
        let mut a = app();
        a.playlist.set(vec![Entry { path: p, title: "stuck".into(), ..Default::default() }]);
        a.menu_action("misc:reread", None);
    });
    assert!(ok, "Read extended info was not back in 20 s: the window thread waits in open() of the song");
}

#[test]
fn favorites_on_a_drive_that_does_not_answer() {
    let ok = comes_back("fav", |p| {
        let mut a = app();
        a.open_wait = Duration::from_millis(100);
        a.lib_send(vec![Item::track(format!("file\u{1f}{}", p.display()), "stuck")], true);
    });
    assert!(ok, "Enqueue from Favorites was not back in 20 s: the window thread waits in open() of the song");
}

/// How long the window stands still while a long recording's title is saved.
#[test]
fn saving_a_tag_of_a_long_recording() {
    let d = dir("long");
    let p = d.join("mix.wav");
    wav(&p, 3 * 3600);
    let mut a = app();
    a.playlist.set(vec![Entry { path: p, title: "mix".into(), ..Default::default() }]);
    a.info_show(Some(0));
    a.info.view.fields[0].1.value = "New".into();
    let t = Instant::now();
    a.info_save();
    let took = t.elapsed();
    a.finish_saving();
    let said = a.info.view.status.clone();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(said, "Saved");
    // (3 s are waited in tests, 0.12 for real; the saving itself took 10 here.)
    assert!(took < Duration::from_secs(4), "the window stood still for {took:?} (476 MB file, local SSD)");
}

/// A whole date typed in the Year field.
#[test]
fn a_date_typed_as_the_year() {
    let d = dir("year");
    let p = d.join("a.mp3");
    let frame = |id: &[u8; 4], body: &[u8]| [&id[..], &(body.len() as u32).to_be_bytes(), &[0, 0], body].concat();
    let frames = [frame(b"TIT2", b"\x03Old"), frame(b"TDRC", b"\x032001-05-03")].concat();
    let mut file = [&b"ID3\x04\0\0\0\0"[..], &[(frames.len() >> 7) as u8, (frames.len() & 127) as u8], &frames].concat();
    let mut audio = vec![0u8; 417];
    audio[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    file.extend(audio.repeat(50));
    std::fs::write(&p, &file).unwrap();
    let mut a = app();
    a.playlist.set(vec![Entry { path: p.clone(), title: "Old".into(), ..Default::default() }]);
    a.info_show(Some(0));
    assert_eq!(a.info.view.fields[3].1.value, "2001");
    a.info.view.fields[3].1.value = "2001-05-04".into();
    a.info_save();
    let after = std::fs::read(&p).unwrap();
    let _ = std::fs::remove_dir_all(&d);
    let said = a.info.view.status.clone();
    assert!(after.windows(4).any(|w| w == b"2001"), "it said {said:?}, and the file has no year at all any more");
}

/// `gamp song.wav` in a terminal, Gamp not open: main.rs hands the argument over as it is.
#[test]
fn a_file_named_from_a_terminal_is_there_next_time() {
    let d = dir("rel").canonicalize().unwrap();
    wav(&d.join("song.wav"), 1);
    let up: PathBuf = std::env::current_dir().unwrap().canonicalize().unwrap().components().skip(1).map(|_| "..").collect();
    let given = up.join(d.strip_prefix("/").unwrap()).join("song.wav");
    assert!(given.exists() && given.is_relative());
    let mut a = app();
    a.data_dir = d.join("data");
    a.open_files(vec![given], true);
    a.save_session();
    let mut b = app();
    b.data_dir = d.join("data");
    b.load_session().unwrap();
    let kept = b.playlist.entries[0].path.clone();
    let _ = std::fs::remove_dir_all(&d);
    assert!(kept.is_absolute(), "the session keeps {kept:?}: started from anywhere else, the song is missing");
}

/// "Play all" in a big library.
#[test]
fn play_all_of_a_big_library() {
    let mut a = app();
    let items: Vec<Item> = (0..6000).map(|i| Item { url: Some(format!("/media/podcasts/{i}")), ..Item::track(format!("{i}"), format!("Song {i}")) }).collect();
    a.lib_send(items, false);
    let n = a.playlist.entries.len();
    assert!(n == 6000 || a.main.message.as_deref().is_some_and(|m| m.contains("5000")), "{n} of 6000 songs came, display: {:?}, status: {:?}", a.main.message, a.lib.view.status);
}

/// `gamp volume 40` (or an assistant): the display goes back to the title.
#[test]
fn messages_go_away_again() {
    let mut left = Vec::new();
    for what in ["volume", "misc:reread", "about"] {
        let mut a = app();
        a.playlist.set(vec![Entry { path: "/nowhere/a.mp3".into(), title: "Song".into(), ..Default::default() }]);
        a.update_title();
        if what == "volume" {
            a.remote("volume", &serde_json::json!({ "level": 40 }), false).unwrap();
        } else {
            a.menu_action(what, None);
        }
        let end = Instant::now() + Duration::from_secs(12);
        while Instant::now() < end && a.main.message.is_some() {
            a.tick();
            std::thread::sleep(Duration::from_millis(33));
        }
        left.extend(a.main.message.clone());
    }
    assert!(left.is_empty(), "after 12 s still in place of the title: {left:?}");
}

/// Windows puts a minimized window at -32000 and winit passes that on.
#[test]
fn a_minimized_window_keeps_its_place() {
    let mut a = app();
    a.moved(Kind::Main, winit::dpi::PhysicalPosition::new(300, 200));
    a.moved(Kind::Main, winit::dpi::PhysicalPosition::new(-32000, -32000));
    let pos = a.win(Kind::Main).unwrap().pos;
    assert_eq!(pos, (300, 200), "that is what the session saves as the window's place");
}

/// `gamp --update` without a connection: "install a newer version without asking, or quit".
#[test]
fn update_from_the_command_line_offline() {
    let mut a = app();
    a.update_now = true;
    let (tx, rx) = std::sync::mpsc::channel();
    a.update_rx = Some(rx);
    tx.send(crate::update::Msg::Checked(Err("offline".into()), true)).unwrap();
    a.update_poll();
    assert!(a.quit, "it stays open, a second Gamp beside the one that is open: {:?}", a.main.message);
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// Two people signed in on one computer: the second one's Gamp.
#[test]
fn another_persons_gamp_does_not_take_the_files() {
    let d = dir("two");
    let port = free_port();
    let first = crate::backend::Backend::start_on(d.join("ann"), None, port, false).unwrap();
    // (The data folder is one for the whole program: the first test's that opened one.)
    let ann = gamp_core::store::data_dir();
    std::fs::create_dir_all(d.join("bob")).unwrap();
    let taken = crate::remote::hand_over_at(port, &d.join("bob"), &[d.join("bob.mp3")]) == crate::remote::Open::Took;
    assert_eq!(crate::remote::hand_over_at(port, &ann, &[d.join("ann.mp3")]), crate::remote::Open::Took, "her own does");
    drop(first);
    let _ = std::fs::remove_dir_all(&d);
    assert!(!taken, "Bob's Gamp gives its file to Ann's and ends (main.rs: hand_over → return Ok)");
}

/// Another program has port 8742.
#[test]
fn another_program_on_the_port() {
    let d = dir("port");
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let r = crate::backend::Backend::start_on(d.join("data"), None, other.local_addr().unwrap().port(), true).map(|b| assert_ne!(b.port, 0)).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(r, Ok(()), "no library, radio, podcasts or streaming in this run");
}

/// Delete my data, where the app was once called Winamp Hub.
#[test]
fn deleted_data_stays_deleted() {
    if let Some(data) = std::env::var_os("REVIEW_FORGET") {
        let mut a = app();
        a.data_dir = data.into();
        a.answered(Answer { ask: Ask::Forget, paths: Vec::new(), yes: true });
        unreachable!("it ends the program");
    }
    let d = dir("forget");
    let (old, data) = (d.join("rocks.winamphub.player"), d.join("co.fillinthe.gamp"));
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("accounts.json"), b"[]").unwrap();
    gamp_core::adopt_old_data(&data);
    assert!(data.join("accounts.json").exists());
    let done = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "review_tests::deleted_data_stays_deleted"]).env("REVIEW_FORGET", &data).env("WINAMP_DATA", &data).status().unwrap();
    assert!(done.success() && !data.exists());
    // The next start (backend.rs: Backend::start).
    gamp_core::adopt_old_data(&data);
    let back = data.join("accounts.json").exists();
    let _ = std::fs::remove_dir_all(&d);
    assert!(!back, "the sign-ins are back after Delete my data and one start");
}

/// Sizes and places as a damaged file may have them: nothing may stop the start.
#[test]
fn strange_numbers_in_the_settings() {
    let d = dir("strange");
    let song = d.join("a.wav");
    wav(&song, 2);
    for (size, pos, start) in [(1u32, 1e300, 1e300), (u32::MAX, -1e300, -5.0), (0, 1e9, 0.0)] {
        let s = serde_json::json!({ "size": 1e300, "playlist_size": [size, size], "library_size": [size.min(3000), size.min(3000)], "vis_size": [size.min(3000), size.min(3000)], "vis_preset": 99999999, "position": pos, "current": 999, "volume": 1e30, "preamp": 1e30, "bands": [1e30, -1e30, 0, 0, 0, 0, 0, 0, 0, 0], "speed": 1e30, "crossfade": 1e30, "tracks": [{ "path": song, "start": start, "duration": -4.0 }] });
        std::fs::write(d.join("session.json"), s.to_string()).unwrap();
        let mut a = app();
        a.data_dir = d.clone();
        assert!(a.load_session().is_some());
        a.size = 1.0;
        a.pl.selected = BTreeSet::from([0]);
        for _ in 0..10 {
            a.tick();
            std::thread::sleep(Duration::from_millis(20));
        }
        for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library, Kind::Vis] {
            a.redraw(k);
        }
        a.save_session();
        let mut b = app();
        b.data_dir = d.clone();
        assert!(b.load_session().is_some(), "what it saved can't be read again");
    }
    let _ = std::fs::remove_dir_all(&d);
}
