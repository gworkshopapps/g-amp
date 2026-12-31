//! Faults found in the second round of reading (December 30, 2026), each by the test that showed it.
//! The ignored ones: HTTPS_PROXY=http://127.0.0.1:18999 (nobody outside is asked), --ignored --test-threads=1.
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gamp_audio::OutputKind;

use super::*;
use crate::remote::{Open, hand_over_at};
use crate::update::{Msg, Release};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-round2-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn offline() {
    assert_eq!(std::env::var("HTTPS_PROXY").as_deref(), Ok("http://127.0.0.1:18999"), "set it: these tests must not reach ListenBrainz");
}

fn wav(path: &Path, secs: u32) {
    let (rate, n) = (8000u32, 8000 * secs * 2);
    let mut b = [&b"RIFF"[..], &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
    b.resize(44 + n as usize, 0);
    std::fs::write(path, b).unwrap();
}

/// Answers every request like Gamp's own server would.
fn own_server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            std::thread::spawn(move || {
                let _ = s.read(&mut [0; 4096]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 9\r\nConnection: close\r\n\r\n{\"ok\":{}}");
            });
        }
    });
    port
}

#[test]
#[ignore = "alone, with HTTPS_PROXY=http://127.0.0.1:18999: it changes the environment, or would reach outside"]
fn a_proxy_for_the_web_does_not_stand_before_gamps_own_server() {
    let port = own_server();
    let data = dir("proxy");
    assert_eq!(hand_over_at(port, &data, &[]), Open::Took, "without a proxy");
    // As in /etc/environment at many workplaces.
    unsafe { std::env::set_var("http_proxy", "http://127.0.0.1:9") };
    let took = hand_over_at(port, &data, &[]);
    let song = crate::stream::HttpSource::open(&format!("http://127.0.0.1:{port}/media/local/1")).map(drop).map_err(|e| e.to_string());
    unsafe { std::env::remove_var("http_proxy") };
    assert!(took == Open::Took && song.is_ok(), "the open Gamp: {took:?}; a song from the library: {song:?}");
}

#[test]
fn a_list_that_did_not_change_is_not_written_again_and_again() {
    use std::os::unix::fs::MetadataExt;
    let data = dir("writes");
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.data_dir = data.clone();
    app.playlist.set((0..20_000).map(|i| Entry { path: format!("/Volumes/Music/Some Artist/Some Album/{i:05} Some Song.flac").into(), artist: "Some Artist".into(), title: format!("Some Song {i}"), duration: Some(200.0), ..Default::default() }).collect());
    let mut save = || {
        app.last_save = Instant::now().checked_sub(Duration::from_secs(11)).unwrap();
        let t = Instant::now();
        app.save_tick();
        let m = std::fs::metadata(data.join("session.json")).unwrap();
        (m.ino(), m.len(), t.elapsed())
    };
    let all: Vec<_> = (0..5).map(|_| save()).collect();
    println!("(file, bytes, time on the window thread) {all:?}");
    let _ = std::fs::remove_dir_all(&data);
    let written = 1 + all.windows(2).filter(|w| w[0].0 != w[1].0).count();
    assert_eq!(written, 1, "nothing changed, and {} MB were written {written} times in 50 s", all[0].1 >> 20);
}

#[test]
#[ignore = "alone, with HTTPS_PROXY=http://127.0.0.1:18999: it changes the environment, or would reach outside"]
fn an_urgent_update_is_found_while_an_older_one_waits() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.update = Some(Release { version: "9.0.0".into(), page: String::new(), asset: None, sha256: String::new(), notes: String::new(), urgent: false });
    app.update_checked = Instant::now().checked_sub(crate::update::CHECK_EVERY * 3).unwrap();
    app.update_tick();
    // (Put right, this asks GitHub: the answer isn't waited for.)
    assert!(app.update_rx.is_some(), "18 hours later nobody has asked whether there is anything newer than 9.0.0");
}

/// Programs Gamp starts by name, replaced by harmless ones.
fn with_path<R>(name: &str, script: &str, f: impl FnOnce() -> R) -> R {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir("bin");
    std::fs::write(bin.join(name), format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    let was = std::env::var_os("PATH").unwrap();
    unsafe { std::env::set_var("PATH", format!("{}:{}", bin.display(), was.to_string_lossy())) };
    let r = f();
    unsafe { std::env::set_var("PATH", was) };
    r
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "alone, with HTTPS_PROXY=http://127.0.0.1:18999: it changes the environment, or would reach outside"]
fn gamp_update_that_cannot_install_leaves_no_second_gamp() {
    let data = dir("update");
    let quit = with_path("open", "exit 0", || {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = data.clone();
        app.update_now = true; // gamp --update
        let r = Release { version: "9.0.0".into(), page: "about:blank".into(), asset: None, sha256: String::new(), notes: String::new(), urgent: false };
        app.update = Some(r.clone());
        let (tx, rx) = mpsc::channel();
        app.update_rx = Some(rx);
        tx.send(Msg::Ready(data.join("new.app"), r)).unwrap();
        app.update_poll();
        println!("said: {:?}", app.main.message);
        app.quit
    });
    assert!(quit, "`gamp --update` couldn't replace the app, and stays open as a second Gamp");
}

fn queue(d: &Path) -> Vec<serde_json::Value> {
    std::fs::read(d.join("scrobble-queue.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn scrobbling(d: &Path) -> crate::social::Social {
    offline();
    let mut s = crate::social::Social::new(d);
    s.accounts.listenbrainz = Some(("token".into(), "ann".into()));
    s.save();
    s
}

fn song() -> Entry {
    Entry { path: "/m/a.mp3".into(), artist: "Band".into(), title: "Song".into(), duration: Some(31.0), ..Default::default() }
}

/// A song of 31 s, heard for 17 of them.
fn hear(s: &mut crate::social::Social) {
    for i in 0..17 {
        s.tick(&song(), f64::from(i), Some(31.0), true);
        std::thread::sleep(Duration::from_millis(1000));
    }
    s.tick(&song(), 17.0, Some(31.0), true);
}

#[test]
#[ignore = "alone, with HTTPS_PROXY=http://127.0.0.1:18999: it changes the environment, or would reach outside"]
fn a_song_on_repeat_is_scrobbled_each_time() {
    let d = dir("repeat");
    let mut s = scrobbling(&d);
    hear(&mut s);
    assert_eq!(queue(&d).len(), 1, "the first time");
    hear(&mut s); // from its start again: Repeat, or Play the next day
    assert_eq!(queue(&d).len(), 2, "heard twice, passed on once");
}

#[test]
#[ignore = "alone, with HTTPS_PROXY=http://127.0.0.1:18999: it changes the environment, or would reach outside"]
fn a_scrobble_says_when_the_song_was_played() {
    let d = dir("when");
    let mut s = scrobbling(&d);
    // Gamp opens with last time's song, paused; it is played later on.
    s.tick(&song(), 0.0, Some(31.0), false);
    std::thread::sleep(Duration::from_secs(6));
    let begun = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    hear(&mut s);
    let at = queue(&d)[0]["at"].as_i64().unwrap();
    assert!(at >= begun - 1, "played at {begun}, passed on as {at}: {} s before (when Gamp opened)", begun - at);
}

#[test]
#[ignore = "alone, with HTTPS_PROXY=http://127.0.0.1:18999: it changes the environment, or would reach outside"]
fn the_song_picked_by_hand_is_said_to_be_playing_now() {
    offline();
    let d = dir("now");
    let asked = Arc::new(AtomicUsize::new(0));
    let (l, n) = (TcpListener::bind("127.0.0.1:18999").unwrap(), asked.clone());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            n.fetch_add(1, Ordering::SeqCst);
            let _ = s.read(&mut [0; 1024]);
            let _ = s.write_all(b"HTTP/1.1 502 no\r\nContent-Length: 0\r\n\r\n");
        }
    });
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.data_dir = d.clone();
    app.social = scrobbling(&d);
    for i in 0..3 {
        wav(&d.join(format!("{i}.wav")), 20);
    }
    app.playlist.set((0..3).map(|i| Entry { path: d.join(format!("{i}.wav")), artist: "Band".into(), title: format!("Song {i}"), duration: Some(20.0), ..Default::default() }).collect());
    let mut told = Vec::new();
    for i in 0..3 {
        let before = asked.load(Ordering::SeqCst);
        app.play_index(i);
        let end = Instant::now() + Duration::from_secs(6);
        while Instant::now() < end {
            app.tick();
            std::thread::sleep(Duration::from_millis(33));
        }
        assert!(app.main.state == PlayState::Playing && app.playlist.current == i, "row {i} plays");
        told.push(asked.load(Ordering::SeqCst) - before);
    }
    // The counter does count: a song that is said to play from its first moment.
    let before = asked.load(Ordering::SeqCst);
    app.social.tick(&song(), 0.0, Some(31.0), true);
    std::thread::sleep(Duration::from_secs(3));
    assert!(asked.load(Ordering::SeqCst) > before, "the test itself doesn't work");
    assert!(told.iter().all(|n| *n > 0), "messages to ListenBrainz for songs 1, 2, 3: {told:?}");
}

/// In 5 s, or it hangs. `fifo` is a file on a drive that doesn't answer.
fn window_waits(name: &str, act: impl FnOnce(&mut App, PathBuf) + Send + 'static) -> bool {
    let fifo = dir("slow").join(name);
    assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let (tx, rx) = mpsc::channel();
    let f = fifo.clone();
    std::thread::spawn(move || {
        let mut app = App::new(OutputKind::Null, None).unwrap();
        app.data_dir = dir("slow-data");
        act(&mut app, f);
        let _ = tx.send(());
    });
    let r = rx.recv_timeout(Duration::from_secs(5));
    let _ = std::fs::OpenOptions::new().write(true).open(&fifo); // let it go
    r.is_err()
}

#[test]
fn a_skin_or_preset_on_a_slow_drive_does_not_hold_the_window() {
    let skin = window_waits("a.wsz", |app, f| drop(app.open_files(vec![f], true)));
    let preset = window_waits("a.eqf", |app, f| drop(app.open_files(vec![f], true)));
    assert!(!skin && !preset, "the window thread waits in read(): skin {skin}, preset {preset}");
}

#[test]
fn a_silent_program_on_the_port_does_not_hold_up_the_start() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for s in l.incoming() {
            held.push(s); // taken, never answered
        }
    });
    let t = Instant::now();
    let who = hand_over_at(port, &dir("silent"), &[]);
    assert!(t.elapsed() < Duration::from_secs(5), "{who:?} after {:?}; main() asks twice before there is a window", t.elapsed());
}

/// Windows keeps ranges of ports for Hyper-V and WSL: nobody is there, and nobody may be.
/// (Here: a port only the system may take.)
#[test]
fn a_port_nobody_may_take_is_not_waited_for() {
    let d = dir("reserved");
    let e = crate::backend::Backend::start_on(d.clone(), None, 81, false).err().expect("only root may take it").to_string();
    let who = hand_over_at(81, &d, &[]);
    assert_ne!(who, Open::Nobody, "the server: {e}. main() goes on asking for 8 s while this says Nobody, at every start");
}
