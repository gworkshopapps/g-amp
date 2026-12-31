//! Faults found in the fourth round of reading (December 31, 2026), each by the test that showed it.
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gamp_audio::OutputKind;

use super::*;

fn limit(secs: u64, f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("not done in {secs} s"),
        _ => {
            if let Err(e) = t.join() {
                std::panic::resume_unwind(e);
            }
        }
    }
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-round4b-{name}-{}", std::process::id()));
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

fn until(app: &mut App, ok: impl Fn(&App) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        app.tick();
        if ok(app) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn ticks(app: &mut App, n: usize) {
    for _ in 0..n {
        app.tick();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn playing(name: &str, n: usize, secs: u32) -> (App, PathBuf) {
    let d = dir(name);
    let files = (0..n).map(|i| wav(&d.join(format!("{i:02}.wav")), secs)).collect();
    let mut a = app(&d);
    a.open_files(files, true);
    assert!(until(&mut a, |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.05), "never played");
    (a, d)
}

/// A second of sound made by ffmpeg (without it, the test passes over itself).
fn fixture(name: &str, d: &Path) -> Option<PathBuf> {
    let to = d.join(name);
    let made = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000:duration=1", "-metadata", "title=Old", "-metadata", "artist=Band", "-id3v2_version", "0", "-write_id3v1", "0"])
        .args(if name.ends_with("ogg") { &["-ac", "2", "-c:a", "vorbis", "-strict", "-2"][..] } else { &[] })
        .arg(&to)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        return None;
    }
    if name.ends_with("mp3") {
        // As iTunes writes it: its volume note first, then the comment.
        let mut body = Vec::new();
        for (id, v) in [("TIT2", &b"\0Old"[..]), ("COMM", b"\0engiTunNORM\0 0000 1111"), ("COMM", b"\0eng\0Hello")] {
            body.extend(id.as_bytes());
            body.extend((v.len() as u32).to_be_bytes());
            body.extend([0, 0]);
            body.extend(v);
        }
        let head = [&b"ID3\x03\0\0\0\0"[..], &[(body.len() >> 7) as u8, (body.len() & 0x7f) as u8]].concat();
        let sound = std::fs::read(&to).unwrap();
        std::fs::write(&to, [head, body, sound].concat()).unwrap();
    }
    Some(to)
}

/// Opens the box on a file, types `new` over the fields, saves; what it says, and what it shows then.
fn edit(a: &mut App, file: &Path, new: &[(usize, &str)]) -> (String, Vec<String>, Vec<String>) {
    a.playlist.set(vec![Entry::read(file)]);
    a.sync_playlist();
    a.info_show(Some(0));
    assert!(until(a, |a| a.info.path.is_some()), "never read");
    let before: Vec<String> = a.info.view.fields.iter().map(|f| f.1.value.clone()).collect();
    for (i, v) in new {
        a.info.view.fields[*i].1.value = (*v).to_owned();
    }
    a.info_save();
    assert!(until(a, |a| a.info.saving == 0), "never saved");
    let status = a.info.view.status.clone();
    a.info_hide();
    a.info_show(Some(0));
    assert!(until(a, |a| a.info.path.is_some()), "never read again");
    let after = a.info.view.fields.iter().map(|f| f.1.value.clone()).collect();
    (status, before, after)
}

/// A song by two artists: the box shows the first; that one corrected, the other must stay.
#[test]
fn a_second_artist_stays() {
    use lofty::config::{ParseOptions, WriteOptions};
    use lofty::prelude::*;
    limit(100, || {
        let d = dir("two");
        let mut a = app(&d);
        let mut bad = Vec::new();
        for f in ["a.ogg", "a.opus"] {
            let Some(p) = fixture(f, &d) else { return };
            let artists = |p: &Path| -> Vec<String> {
                let mut o = std::fs::File::open(p).unwrap();
                let tag = if f == "a.ogg" { lofty::ogg::VorbisFile::read_from(&mut o, ParseOptions::new()).unwrap().vorbis_comments().clone() } else { lofty::ogg::OpusFile::read_from(&mut o, ParseOptions::new()).unwrap().vorbis_comments().clone() };
                tag.get_all("ARTIST").map(str::to_owned).collect()
            };
            let mut o = std::fs::File::open(&p).unwrap();
            if f == "a.ogg" {
                let mut v = lofty::ogg::VorbisFile::read_from(&mut o, ParseOptions::new()).unwrap();
                v.vorbis_comments_mut().push("ARTIST".into(), "Guest".into());
                v.save_to_path(&p, WriteOptions::default()).unwrap();
            } else {
                let mut v = lofty::ogg::OpusFile::read_from(&mut o, ParseOptions::new()).unwrap();
                v.vorbis_comments_mut().push("ARTIST".into(), "Guest".into());
                v.save_to_path(&p, WriteOptions::default()).unwrap();
            }
            assert_eq!(artists(&p), ["Band", "Guest"]);
            let (s, ..) = edit(&mut a, &p, &[(1, "The Band")]);
            println!("{f}: {s}, artists now {:?}", artists(&p));
            if s == "Saved" && artists(&p) != ["The Band", "Guest"] {
                bad.push(format!("{f}: said Saved, artists now {:?}", artists(&p)));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    });
}

/// An MP3 as iTunes makes it: its volume note isn't the comment, and a comment can be written.
#[test]
fn a_comment_in_an_mp3_from_itunes() {
    limit(60, || {
        let d = dir("itunes");
        let mut a = app(&d);
        let Some(p) = fixture("itunes.mp3", &d) else { return };
        let (title, before, _) = edit(&mut a, &p, &[(0, "New")]);
        let (comment, ..) = edit(&mut a, &p, &[(0, "Newer"), (6, "Mine")]);
        println!("comment shown {:?}; title alone: {title}; title and comment: {comment}", before[6]);
        assert_eq!((before[6].as_str(), comment.as_str()), ("Hello", "Saved"));
    });
}

/// A book in chapters, left in the second: the first one, double-clicked, plays; Previous gets there too.
#[test]
fn the_first_chapter_can_be_picked() {
    limit(120, || {
        let d = dir("book");
        let file = wav(&d.join("book.wav"), 300);
        let part = |n: usize| Entry { path: file.clone(), title: format!("Chapter {}", n + 1), start: n as f64 * 100.0, end: (n < 2).then_some((n + 1) as f64 * 100.0), duration: Some(100.0), spoken: true, ..Default::default() };
        let mut heard = Vec::new();
        for previous in [false, true] {
            let mut a = app(&d);
            a.playlist.set((0..3).map(part).collect());
            a.sync_playlist();
            // Listening to chapter 2, 50 s in; its place is kept as it always is.
            a.play_index(1);
            assert!(until(&mut a, |a| a.playlist.current == 1 && a.main.elapsed > 0.05 && a.main.state == PlayState::Playing));
            a.places.remember(&file.to_string_lossy(), 150.0);
            if previous { a.step(false) } else { a.play_index(0) }
            ticks(&mut a, 60);
            println!("previous {previous}: row {}, {:.1} s in it", a.playlist.current + 1, a.main.elapsed);
            heard.push(a.playlist.current);
        }
        assert_eq!(heard, [0, 0], "asked for chapter 1 (row 0)");
    });
}

/// Shuffling: a song taken off the list mustn't bring back those already heard, nor end Previous.
#[test]
fn removing_a_song_while_shuffling() {
    limit(150, || {
        let mut again = 0;
        let mut back = 0;
        for round in 0..5 {
            let (mut a, _d) = playing(&format!("shuffle{round}"), 12, 60);
            a.menu_action("play:shuffle", None);
            let name = |a: &App| a.playlist.current().unwrap().path.clone();
            let mut heard = vec![name(&a)];
            for _ in 0..6 {
                a.step(true);
                heard.push(name(&a));
            }
            let before = heard[5].clone();
            // One not heard yet goes.
            let gone = (0..12).find(|i| !heard.contains(&a.playlist.entries[*i].path)).unwrap();
            a.pl.selected = BTreeSet::from([gone]);
            a.menu_action("pl:remove", None);
            a.step(false);
            back += usize::from(name(&a) != before);
            if name(&a) == before {
                a.step(true);
            }
            for _ in 0..4 {
                a.step(true);
                again += usize::from(heard.contains(&name(&a)));
            }
        }
        println!("of 20 songs after the removal {again} had been heard; Previous failed {back} of 5");
        assert_eq!((again, back), (0, 0));
    });
}

/// The same book opened again: it goes on in the second chapter, where it was left.
#[test]
fn a_book_opened_again_goes_on_in_its_chapter() {
    limit(120, || {
        let d = dir("book-again");
        let file = wav(&d.join("book.wav"), 300);
        let part = |n: usize| Entry { path: file.clone(), title: format!("Chapter {}", n + 1), start: n as f64 * 100.0, end: (n < 2).then_some((n + 1) as f64 * 100.0), duration: Some(100.0), spoken: true, ..Default::default() };
        let mut a = app(&d);
        a.places.remember(&file.to_string_lossy(), 150.0);
        a.put_entries((0..3).map(part).collect(), true);
        assert!(until(&mut a, |a| a.main.state == PlayState::Playing && a.main.elapsed > 49.0), "row {}, {:.1} s", a.playlist.current, a.main.elapsed);
        ticks(&mut a, 40);
        assert_eq!(a.playlist.current, 1);
        assert!((49.0..60.0).contains(&a.main.elapsed), "{:.1} s in it", a.main.elapsed);
    });
}

/// Rows taken away: the playing one stays, or the one after it is next.
#[test]
fn rows_that_stay_keep_their_order() {
    let row = |i: usize| Entry { title: i.to_string(), ..Default::default() };
    let mut p = crate::playlist::Playlist::default();
    p.set((0..6).map(row).collect());
    p.current = 2;
    assert!(p.keep(&BTreeSet::from([0, 2, 5])));
    assert_eq!((p.current, p.after(p.current)), (1, Some(2)));
    assert!(p.keep(&BTreeSet::from([0, 2])));
    assert_eq!((p.current, p.current().unwrap().title.as_str()), (1, "5"));
    assert!(!p.keep(&BTreeSet::from([0])));
    assert_eq!(p.current, 0);
    assert!(!p.keep(&BTreeSet::new()));
    assert_eq!((p.current, p.entries.len()), (0, 0));
}

fn ffmpeg(args: &[&str], to: &Path) {
    assert!(std::process::Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).arg(to).status().unwrap().success());
}

fn book(d: &Path) -> (PathBuf, Vec<Entry>) {
    let file = wav(&d.join("book.wav"), 300);
    let part = |n: usize| Entry { path: file.clone(), title: format!("Chapter {}", n + 1), start: n as f64 * 100.0, end: (n < 2).then_some((n + 1) as f64 * 100.0), duration: Some(100.0), spoken: true, ..Default::default() };
    let parts = (0..3).map(part).collect();
    (file, parts)
}

/// Title and album corrected in an Ogg by two artists: these stay in their order.
#[test]
fn the_artists_keep_their_order() {
    use lofty::config::{ParseOptions, WriteOptions};
    use lofty::prelude::*;
    limit(120, || {
        let d = dir("order");
        if fixture("probe.ogg", &d).is_none() {
            return;
        }
        let mut a = app(&d);
        let p = d.join("a.ogg");
        ffmpeg(&["-f", "lavfi", "-i", "sine=duration=1:sample_rate=48000", "-ac", "2", "-c:a", "vorbis", "-strict", "-2"], &p);
        let read = || lofty::ogg::VorbisFile::read_from(&mut std::fs::File::open(&p).unwrap(), ParseOptions::new()).unwrap();
        let mut f = read();
        let t = f.vorbis_comments_mut();
        let keys: Vec<String> = t.items().map(|(k, _)| k.to_owned()).collect();
        keys.iter().for_each(|k| drop(t.remove(k).count()));
        for (k, v) in [("TITLE", "Old"), ("ARTIST", "Band"), ("ARTIST", "Guest"), ("GENRE", "Rock"), ("GENRE", "Pop"), ("ALBUM", "Old album")] {
            t.push(k.into(), v.into());
        }
        f.save_to_path(&p, WriteOptions::default()).unwrap();
        let all = |k: &str| read().vorbis_comments().get_all(k).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(all("ARTIST"), ["Band", "Guest"]);
        let (said, ..) = edit(&mut a, &p, &[(0, "New"), (2, "New album"), (4, "3")]);
        let (gone, ..) = edit(&mut a, &p, &[(4, "")]);
        assert_eq!(gone, "Saved");
        println!("said {said}; artists {:?}, genres {:?}; the list shows {:?}", all("ARTIST"), all("GENRE"), a.playlist.entries[0].artist);
        assert_eq!((said.as_str(), all("ARTIST"), all("GENRE")), ("Saved", vec!["Band".to_owned(), "Guest".into()], vec!["Rock".to_owned(), "Pop".into()]));
    });
}

/// The library's Enqueue on an empty list, then Play: the book goes on where it was left.
#[test]
fn a_book_enqueued_and_played_goes_on() {
    limit(200, || {
        let d = dir("book");
        let (file, parts) = book(&d);
        let mut said = Vec::new();
        for enqueue in [false, true] {
            let mut a = app(&d);
            a.places.remember(&file.to_string_lossy(), 150.0);
            a.lib_sent(parts.clone(), enqueue);
            if enqueue {
                a.play();
            }
            assert!(until(&mut a, |a| a.main.state == PlayState::Playing && a.seek_wait.is_none() && a.main.elapsed > 0.5));
            println!("enqueue {enqueue}: row {}, {:.1} s in it", a.playlist.current + 1, a.main.elapsed);
            said.push((a.playlist.current, a.main.elapsed >= 49.0));
        }
        assert_eq!(said, [(1, true), (1, true)], "(row, near 50 s) with Play, and with Enqueue and Play");
    });
}

/// A song, then a book in chapters left in its second: it comes up by itself.
#[test]
fn a_book_that_comes_up_by_itself_goes_on() {
    limit(200, || {
        let d = dir("book-next");
        let (file, parts) = book(&d);
        let mut a = app(&d);
        a.places.remember(&file.to_string_lossy(), 150.0);
        let mut all = vec![Entry::read(&wav(&d.join("song.wav"), 3))];
        all.extend(parts);
        a.put_entries(all, true);
        assert!(until(&mut a, |a| a.playlist.current > 0 && a.main.state == PlayState::Playing && a.main.elapsed > 0.5));
        println!("after the song: row {}, {:.1} s in it", a.playlist.current + 1, a.main.elapsed);
        assert_eq!((a.playlist.current, a.main.elapsed >= 49.0), (2, true), "chapter 2, where it was left");
    });
}

/// The same with Next; and a place kept for a book that left the list is no other song's.
#[test]
fn a_book_reached_with_next_goes_on() {
    limit(200, || {
        let d = dir("book-skip");
        let (file, parts) = book(&d);
        let mut a = app(&d);
        a.places.remember(&file.to_string_lossy(), 150.0);
        let song = Entry::read(&wav(&d.join("song.wav"), 60));
        a.put_entries([vec![song], parts.clone()].concat(), true);
        assert!(until(&mut a, |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.3));
        a.step(true);
        assert!(until(&mut a, |a| a.playlist.current == 2 && a.main.state == PlayState::Playing && (49.0..70.0).contains(&a.main.elapsed)), "row {}, {:.1} s", a.playlist.current, a.main.elapsed);
        // Previous goes to the chapter before, from its start.
        a.step(false);
        assert!(until(&mut a, |a| a.playlist.current == 1 && a.main.state == PlayState::Playing && (0.1..30.0).contains(&a.main.elapsed)), "row {}, {:.1} s", a.playlist.current, a.main.elapsed);

        let mut a = app(&d);
        a.places.remember(&file.to_string_lossy(), 150.0);
        let mut talk = Entry::read(&wav(&d.join("talk.wav"), 200));
        talk.spoken = true;
        a.places.remember(&talk.file_key(), 90.0);
        a.lib_sent(parts, true);
        a.menu_action("pl:clear", None);
        a.lib_sent(vec![talk], true);
        a.play();
        assert!(until(&mut a, |a| a.main.state == PlayState::Playing && a.main.elapsed > 89.0), "{:.1} s", a.main.elapsed);
    });
}
