//! From the fourth round of reading (December 31, 2026): an audiobook in several files, and the speed.
use super::*;
use std::time::{Duration, Instant};

fn wav(path: &std::path::Path, secs: u32) -> PathBuf {
    let (rate, n) = (8000u32, 8000 * secs * 2);
    let mut b = [&b"RIFF"[..], &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes(), b"data", &n.to_le_bytes()].concat();
    b.resize(44 + n as usize, 0);
    std::fs::write(path, b).unwrap();
    path.to_path_buf()
}

fn until(app: &mut App, what: &str, ok: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(200);
    while !ok(app) {
        assert!(Instant::now() < end, "{what}: {:?}", app.player.status());
        app.tick();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Seconds of the book for each second of another player at the usual speed.
fn pace(app: &mut App, clock: &gamp_audio::Player, secs: f64) -> f64 {
    let (a, c) = (app.player.status().position, clock.status().position);
    until(app, "goes on", |x| x.player.status().position >= a + secs);
    (app.player.status().position - a) / (clock.status().position - c)
}

#[test]
fn the_next_chapter_keeps_the_speed_chosen_in_this_one() {
    let d = std::env::temp_dir().join(format!("gamp-round4-{}", std::process::id()));
    let book = d.join("audiobooks");
    std::fs::create_dir_all(&book).unwrap();
    let mut app = App::new(gamp_audio::OutputKind::Null, None).unwrap();
    app.data_dir = d.join("data");
    std::fs::create_dir_all(&app.data_dir).unwrap();
    let clock = gamp_audio::Player::new(gamp_audio::OutputKind::Null).unwrap();
    clock.load(Input::file(&wav(&d.join("clock.wav"), 600)).unwrap(), true);
    app.open_files(vec![wav(&book.join("1.wav"), 14), wav(&book.join("2.wav"), 14)], true);
    until(&mut app, "first plays, next lined up", |a| a.player.status().position > 1.0 && a.player.queued_track().is_some());
    assert!(app.playlist.entries.iter().all(|e| e.spoken));
    app.set_speed(2.0);
    until(&mut app, "faster", |a| a.player.status().position > 3.0);
    let one = pace(&mut app, &clock, 6.0);
    until(&mut app, "the second", |a| a.playlist.current == 1 && (1.0..3.0).contains(&a.player.status().position));
    let two = pace(&mut app, &clock, 6.0);
    let _ = std::fs::remove_dir_all(&d);
    println!("first {one:.2}x, second {two:.2}x");
    assert!(one > 1.6, "control: the first at {one:.2}x");
    assert!(two > 1.6, "2x was chosen; the first file went at {one:.2}x, the next one at {two:.2}x");
}
