//! A second look at the fixes of December 30, 2026: what they missed or broke.
use super::*;
use gamp_core::sources::Item as Song;

fn app() -> App {
    App::new(OutputKind::Null, None).unwrap()
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-fixes-{name}-{}", std::process::id()));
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

fn tags(p: &std::path::Path) -> (String, String) {
    use lofty::file::TaggedFileExt;
    use lofty::prelude::*;
    let f = gamp_core::library::read_tags(p).unwrap();
    let t = f.primary_tag();
    (t.and_then(|t| t.title().map(|s| s.into_owned())).unwrap_or_default(), t.and_then(|t| t.artist().map(|s| s.into_owned())).unwrap_or_default())
}

fn entry(p: &std::path::Path) -> Entry {
    Entry { path: p.to_path_buf(), title: "mix".into(), ..Default::default() }
}

/// Play from Favorites on a slow drive, then play something else: the later choice stays.
#[cfg(unix)]
#[test]
fn the_song_chosen_last_plays() {
    let d = dir("late");
    let fifo = d.join("slow.mp3");
    assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
    let mut a = app();
    a.open_wait = Duration::from_millis(100);
    a.lib_send(vec![Song::track(format!("file\u{1f}{}", fifo.display()), "slow")], false);
    assert_eq!(a.opening.len(), 1, "still being read");
    a.lib_send(vec![Song { url: Some("/media/podcasts/new".into()), ..Song::track("n", "Chosen last") }], false);
    assert_eq!(a.playlist.entries[0].title, "Chosen last");
    // The drive wakes up.
    drop(std::fs::OpenOptions::new().write(true).open(&fifo).unwrap());
    let end = Instant::now() + Duration::from_secs(30);
    while !a.opening.is_empty() && Instant::now() < end {
        // (Whoever opens it a second time gets its end as well.)
        use std::os::unix::fs::OpenOptionsExt;
        let _ = std::fs::OpenOptions::new().write(true).custom_flags(0x4).open(&fifo);
        a.open_poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(a.opening.is_empty(), "never answered");
    let now: Vec<_> = a.playlist.entries.iter().map(|e| e.title.clone()).collect();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(now, ["Chosen last"], "the older choice took its place");
}

/// Enter, one more field, Enter, while the first is still being written.
#[test]
fn saved_means_saved() {
    let d = dir("twice");
    let p = d.join("mix.wav");
    wav(&p, 3 * 3600);
    let mut a = app();
    a.playlist.set(vec![entry(&p)]);
    a.info_show(Some(0));
    a.info.view.fields[0].1.value = "New".into();
    a.info_save();
    assert_eq!(a.info.saving, 1, "too fast here to see anything");
    a.info.view.fields[1].1.value = "Artist".into();
    a.info_save();
    a.finish_saving();
    let (said, got) = (a.info.view.status.clone(), tags(&p));
    let _ = std::fs::remove_dir_all(&d);
    assert!(got.1 == "Artist" || said != "Saved", "it says {said:?}, the box shows the artist {:?}, the file has {got:?}", a.info.view.fields[1].1.value);
}

/// Another song's tags saved while the first is still being written.
#[test]
fn the_next_song_is_saved_too() {
    let d = dir("next");
    let (p, q) = (d.join("mix.wav"), d.join("b.wav"));
    wav(&p, 3 * 3600);
    wav(&q, 1);
    let mut a = app();
    a.playlist.set(vec![entry(&p), entry(&q)]);
    a.info_show(Some(0));
    a.info.view.fields[0].1.value = "New".into();
    a.info_save();
    assert_eq!(a.info.saving, 1, "too fast here to see anything");
    a.info_show(Some(1));
    a.info.view.fields[0].1.value = "Second".into();
    a.info_save();
    let (status, message) = (a.info.view.status.clone(), a.main.message.clone());
    a.finish_saving();
    let got = tags(&q);
    let _ = std::fs::remove_dir_all(&d);
    assert!(got.0 == "Second" || !status.is_empty() || message.is_some(), "Save did nothing and said nothing: the file has {got:?}");
}

/// The box closed and opened again while its song is being written.
#[test]
fn a_saved_title_is_not_taken_back() {
    let d = dir("back");
    let p = d.join("mix.wav");
    wav(&p, 3 * 3600);
    let mut a = app();
    a.playlist.set(vec![entry(&p)]);
    a.info_show(Some(0));
    a.info.view.fields[0].1.value = "New".into();
    a.info_save();
    assert_eq!(a.info.saving, 1, "too fast here to see anything");
    a.info_hide();
    a.info_show(Some(0));
    a.finish_saving();
    let first = tags(&p);
    let shown = a.info.view.fields[0].1.value.clone();
    // Now the artist.
    a.info.view.fields[1].1.value = "Artist".into();
    a.info_save();
    a.finish_saving();
    let got = tags(&p);
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(first.0, "New");
    assert_eq!(got, ("New".into(), "Artist".into()), "only the artist was changed (the box showed the title {shown:?})");
}

fn stack() -> App {
    let mut a = app();
    a.wins.get_mut(&Kind::Library).unwrap().show(false);
    a.wins.get_mut(&Kind::Vis).unwrap().show(false);
    a
}

const DOCKED: [Kind; 3] = [Kind::Main, Kind::Eq, Kind::Playlist];

fn together(a: &App) -> Result<(), String> {
    let r: Vec<Rect> = DOCKED.iter().map(|k| a.rect(*k).unwrap()).collect();
    if (r[1].y, r[2].y) == (r[0].bottom(), r[1].bottom()) { Ok(()) } else { Err(format!("player {}..{}, equalizer {}..{}, playlist from {}", r[0].y, r[0].bottom(), r[1].y, r[1].bottom(), r[2].y)) }
}

fn place(a: &mut App, x: i32, y: i32) {
    let mut y = y;
    for k in DOCKED {
        a.redraw(k);
        a.wins.get_mut(&k).unwrap().move_to(x, y);
        y += a.rect(k).unwrap().h;
    }
}

/// Size 200% to 100% where the system makes a window smaller a moment after it
/// is asked (X11). Without a window, that moment is the redraw.
#[test]
fn another_size_keeps_them_together() {
    let screens = vec![Rect { x: 0, y: 0, w: 3840, h: 2160 }];
    let mut bad = Vec::new();
    for (from, to) in [(2.0, 1.0), (1.0, 2.0), (3.0, 1.0), (3.0, 2.0)] {
        for late in [false, true] {
            let mut a = stack();
            a.size = from;
            place(&mut a, 100, 100);
            for _ in 0..3 {
                a.redock(screens.clone());
            }
            together(&a).unwrap();
            a.set_size(to);
            if late {
                a.redock(screens.clone()); // a tick before the new sizes are there
            }
            for k in DOCKED {
                a.redraw(k);
            }
            for _ in 0..3 {
                a.redock(screens.clone());
            }
            if let Err(e) = together(&a) {
                bad.push(format!("{from} to {to}, late {late}: {e}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The 100% screen the player is on is unplugged: the system puts each window on
/// the 200% one that is left, twice as big (Windows, Linux).
#[test]
fn unplugging_a_screen_of_another_scale_keeps_them_together() {
    let mut a = stack();
    place(&mut a, 4000, 100);
    let left = Rect { x: 0, y: 0, w: 3840, h: 2160 };
    let gone = Rect { x: 3840, y: 0, w: 1920, h: 1080 };
    for _ in 0..3 {
        a.redock(vec![left, gone]);
    }
    together(&a).unwrap();
    for k in DOCKED {
        let w = a.wins.get_mut(&k).unwrap();
        w.frame.set_scale(2);
        w.screen_scale = Some(2.0);
        let y = w.pos.1;
        w.move_to(160, y);
        a.mark(k);
    }
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end {
        a.redock(vec![left]);
        std::thread::sleep(Duration::from_millis(33));
    }
    assert_eq!(together(&a), Ok(()));
}

/// `gamp volume 40`, nobody touching Gamp: as main.rs, which ticks while `busy`.
#[test]
fn a_message_ends_when_nobody_touches_gamp() {
    let mut a = app();
    a.data_dir = dir("idle");
    a.playlist.set(vec![Entry { path: "/nowhere/a.mp3".into(), title: "Song".into(), ..Default::default() }]);
    a.update_title();
    a.stirred = Instant::now() - Duration::from_secs(60);
    a.changed(); // main.rs: user_event
    a.remote("volume", &serde_json::json!({ "level": 40 }), false).unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        a.tick();
        a.save_tick();
        if !a.busy() {
            break; // ControlFlow::Wait: no tick until something happens
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(a.main.message, None, "Gamp went to sleep after {:?} with the message still there", start.elapsed());
}

/// Another program has the port at every start, not only the first.
#[test]
fn the_second_start_beside_another_program() {
    let d = dir("note");
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    std::thread::spawn(move || for s in other.incoming() { drop(s) });
    // main.rs, from hand_over on, with `port` for 8742.
    let start = |d: &std::path::Path| {
        let noted = std::fs::read_to_string(d.join("port")).ok().and_then(|p| p.trim().parse().ok()).unwrap_or(port); // open_port
        let t = Instant::now();
        let _ = crate::remote::hand_over_from(noted, port, d, &[]);
        while t.elapsed() < Duration::from_secs(8) {
            if crate::remote::hand_over_from(noted, port, d, &[]) == crate::remote::Open::Strange {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        t.elapsed()
    };
    let first = start(&d);
    // It ran on another port, and was closed: the note stays (nothing removes it).
    std::fs::write(d.join("port"), std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string()).unwrap();
    let second = start(&d);
    let _ = std::fs::remove_dir_all(&d);
    assert!(second < Duration::from_secs(7), "first start waits {first:?}, the second {second:?} before any window");
}

/// A year typed without dashes.
#[test]
fn a_date_without_dashes() {
    let d = dir("year");
    let p = d.join("a.wav");
    wav(&p, 1);
    let mut a = app();
    a.playlist.set(vec![entry(&p)]);
    let mut said = Vec::new();
    for typed in ["20010504", "2001-05-04", "04.05.2001", "May 4, 2001", "1999?"] {
        a.info_show(Some(0));
        a.info.view.fields[3].1.value = typed.into();
        a.info_save();
        said.push((typed, a.info.view.status.clone(), a.info.view.fields[3].1.value.clone()));
    }
    println!("{said:?}");
    let _ = std::fs::remove_dir_all(&d);
    assert!(said.iter().all(|s| s.1 == "Saved"), "{said:?}");
}

/// Every menu page fits and nothing is lost, also on a tiny screen.
#[test]
fn menus_of_every_size() {
    fn check(items: &[Item], max: u32, rows: &mut Vec<String>) {
        assert!(menu::size(items).1 <= max.max(6 + 36), "{} > {max}", menu::size(items).1);
        for i in items {
            match i {
                Item::Submenu { label, items } if label == "More" => check(items, max, rows),
                Item::Action { id, .. } => rows.push(id.clone()),
                Item::Separator => rows.push("-".into()),
                _ => {}
            }
        }
    }
    for n in [0, 1, 2, 5, 40, 333] {
        for max in [0, 20, 42, 60, 100, 300, 1080] {
            let items: Vec<Item> = (0..n).map(|i| if i % 7 == 3 { Item::Separator } else { Item::action(format!("{i}"), "x") }).collect();
            let want: Vec<String> = (0..n).map(|i| if i % 7 == 3 { "-".into() } else { format!("{i}") }).collect();
            let mut rows = Vec::new();
            check(&fit_menu(items, max), max, &mut rows);
            assert_eq!(rows, want, "{n} rows, {max} high");
        }
    }
}

/// `gamp --update`, and the new version isn't signed by us: no second Gamp stays either.
#[test]
fn a_refused_update_from_the_command_line() {
    let mut a = app();
    a.update_now = true;
    let (tx, rx) = std::sync::mpsc::channel();
    a.update_rx = Some(rx);
    tx.send(crate::update::Msg::Refused).unwrap();
    a.update_poll();
    assert!(a.quit, "it stays open, a second Gamp beside the one that is open: {:?}", a.main.message);
}

/// Saving ended in a panic (here one of symphonia's, which only a debug build has):
/// the box doesn't say "Saving…" for good, and closing Gamp doesn't take a minute.
#[test]
fn a_save_that_ends_badly_is_over() {
    let d = dir("ends");
    let p = d.join("a.wav");
    std::fs::write(&p, include_bytes!("../tests-data/damaged.wav")).unwrap();
    let mut a = app();
    a.playlist.set(vec![entry(&p)]);
    a.info_show(Some(0));
    for (i, t) in ["Néw", "Ann", "", "1999", "4/9", "", "é"].iter().enumerate() {
        a.info.view.fields[i].1.value = t.to_string();
    }
    a.info_save();
    let t = Instant::now();
    a.finish_saving(); // closing Gamp
    let took = t.elapsed();
    let _ = std::fs::remove_dir_all(&d);
    assert!(a.info.saving == 0 && took < Duration::from_secs(5), "the box says {:?}, {} on their way, closing took {took:?}", a.info.view.status, a.info.saving);
}
