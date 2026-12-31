//! Faults found in the second round of reading (December 30, 2026), each by the test that showed it.
use super::*;

fn wav(path: &std::path::Path, secs: u32) {
    let (rate, n) = (22050u32, secs * 22050);
    let mut b = b"RIFF".to_vec();
    b.extend((36 + n * 2).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    b.extend(rate.to_le_bytes());
    b.extend((rate * 2).to_le_bytes());
    b.extend(b"\x02\0\x10\0data");
    b.extend((n * 2).to_le_bytes());
    b.extend((0..n).flat_map(|i| (((i as f32 * 0.06).sin() * 9000.0) as i16).to_le_bytes()));
    std::fs::write(path, b).unwrap();
}

/// Gamp with `n` songs of `secs` seconds, the first one playing.
fn playing(name: &str, n: usize, secs: u32) -> App {
    let dir = std::env::temp_dir().join(format!("gamp-round2-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    (0..n).for_each(|i| wav(&dir.join(format!("{:03}.wav", i + 1)), secs));
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.open_files(vec![dir], true);
    until(&mut app, "the first song", |a| a.main.state == PlayState::Playing && a.main.elapsed > 0.2);
    app
}

fn until(app: &mut App, what: &str, so: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        app.tick();
        if so(app) {
            return;
        }
        assert!(Instant::now() < end, "never: {what} ({:?})", app.player.status());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ticks(app: &mut App, secs: f32) {
    let end = Instant::now() + Duration::from_secs_f32(secs);
    while Instant::now() < end {
        app.tick();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn click_row(app: &mut App, row: i32) {
    app.redraw(Kind::Playlist);
    app.last_click = None;
    app.win_mut(Kind::Playlist).unwrap().cursor = (60, 23 + plw::ROW * row + 4);
    app.press(Kind::Playlist, None);
    app.release(Kind::Playlist, None);
}

/// Stopped, Next twice to get to the song wanted: it stays silent.
#[test]
fn next_twice_while_stopped_stays_silent() {
    let mut app = playing("next", 4, 10);
    app.stop();
    until(&mut app, "stopped", |a| a.main.state == PlayState::Stopped);
    app.step(true);
    ticks(&mut app, 1.0);
    let first = app.main.state;
    app.step(true);
    ticks(&mut app, 1.5);
    assert_eq!((app.playlist.current, app.main.state == PlayState::Playing), (2, false), "after the first Next it was {first:?}; now {:?}, at {:.1} s", app.main.state, app.main.elapsed);
}

/// Forward three times while the first jump is still on its way.
#[test]
fn forward_pressed_quickly_adds_up() {
    let mut app = playing("fwd", 1, 200);
    let at = app.main.elapsed;
    for _ in 0..3 {
        app.menu_action("play:fwd30", None);
    }
    until(&mut app, "there", |a| a.seek_wait.is_none());
    ticks(&mut app, 0.3);
    assert!(app.main.elapsed - at > 85.0, "three times 30 s forward from {at:.1} s came to {:.1} s", app.main.elapsed);
}

/// The same, as on a slow stream: ticks go by before the first jump lands.
#[test]
fn forward_adds_up_on_a_slow_stream() {
    let mut app = playing("slowfwd", 1, 200);
    // The seek that is on its way, as `seek` leaves it for a stream that takes a while.
    app.seek_wait = Some((app.main.elapsed + 30.0, Instant::now()));
    app.tick();
    let shown = app.main.seeking.unwrap() * app.main.duration.unwrap() as f32;
    app.seek_by(30.0);
    let to = app.seek_wait.unwrap().0;
    assert!(to > f64::from(shown) + 25.0, "the bar stood at {shown:.0} s, 30 s forward goes to {to:.0} s");
}

/// Another size: windows that were not docked stay where they were put.
#[test]
fn another_size_leaves_windows_parked_elsewhere() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    for (k, p) in [(Kind::Main, (100, 100)), (Kind::Eq, (100, 216)), (Kind::Playlist, (900, 500)), (Kind::Library, (2500, 300))] {
        app.redraw(k);
        app.wins.get_mut(&k).unwrap().show(true);
        app.wins.get_mut(&k).unwrap().move_to(p.0, p.1);
    }
    app.wins.get_mut(&Kind::Vis).unwrap().show(false);
    app.menu_action("zoom:in", None);
    app.menu_action("zoom:out", None);
    let pos = |k| app.win(k).unwrap().pos;
    assert_eq!((pos(Kind::Playlist), pos(Kind::Library)), ((900, 500), (2500, 300)), "bigger and smaller again");
}

/// A slow finger on a trackpad: many small steps add up.
#[test]
fn slow_scrolling_moves_the_playlist() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.playlist.set((0..500).map(|i| Entry { title: format!("{i}"), ..Default::default() }).collect());
    app.sync_playlist();
    // 100 events of 3 pixels: 300 pixels, 15 lines.
    (0..100).for_each(|_| app.wheel(Kind::Playlist, -3.0 / 20.0));
    assert!(app.pl.top > 20, "300 pixels moved the list {} rows", app.pl.top);
}

/// Click a row, Shift+click below it, then Shift+click above: from the row clicked first.
#[test]
fn shift_click_reaches_from_the_row_clicked() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.pl.height = plw::MIN_HEIGHT + 29 * 8;
    app.playlist.set((0..20).map(|i| Entry { title: format!("{i}"), ..Default::default() }).collect());
    app.sync_playlist();
    click_row(&mut app, 10);
    app.modifiers = ModifiersState::SHIFT;
    click_row(&mut app, 5);
    click_row(&mut app, 14);
    app.modifiers = ModifiersState::empty();
    assert_eq!(app.pl.selected, (10..=14).collect(), "clicked 10, Shift+click 5, Shift+click 14");
}

/// Everything selected, a click on one song, Delete: that song goes, not the whole list.
#[test]
fn a_click_on_one_of_many_selected_picks_that_one() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.playlist.set((0..5).map(|i| Entry { title: format!("{i}"), ..Default::default() }).collect());
    app.sync_playlist();
    app.modifiers = ModifiersState::SUPER;
    app.key(Kind::Playlist, &Key::Character("a".into()), Some("a"));
    app.modifiers = ModifiersState::empty();
    click_row(&mut app, 2);
    app.key(Kind::Playlist, &Key::Named(NamedKey::Delete), None);
    assert_eq!(app.playlist.entries.len(), 4, "left of 5 songs");
}

/// Delete by keyboard, far down the list: Down goes on from there.
#[test]
fn deleting_by_key_keeps_the_place_in_the_list() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.playlist.set((0..100).map(|i| Entry { title: format!("{i}"), ..Default::default() }).collect());
    app.sync_playlist();
    app.pl.selected = BTreeSet::from([60]);
    app.pl.reveal(60);
    app.key(Kind::Playlist, &Key::Named(NamedKey::Delete), None);
    app.key(Kind::Playlist, &Key::Named(NamedKey::ArrowDown), None);
    let at = app.pl.selected.first().copied().unwrap();
    assert!((59..=61).contains(&at), "row 61 was taken away; Down went to row {}", at + 1);
}

/// Jump to File, opened again later: the song that plays is picked.
#[test]
fn jump_opens_on_the_song_that_plays() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.playlist.set((0..50).map(|i| Entry { title: format!("{i}"), ..Default::default() }).collect());
    app.sync_playlist();
    app.jump_show(true);
    app.jump_show(false);
    app.playlist.current = 30; // songs later
    app.sync_playlist();
    app.jump_show(true);
    assert_eq!(app.jump.view.selected, Some(30));
}

/// Ctrl and + on a keyboard where + is Shift and =.
#[test]
fn ctrl_plus_makes_gamp_bigger() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.modifiers = ModifiersState::CONTROL | ModifiersState::SHIFT;
    app.bare_key = Some(Key::Character("=".into()));
    app.key_in(Kind::Main, &Key::Character("+".into()), Some("+"), None);
    assert_eq!(app.size, 1.1);
}

/// Shift+V, then another song picked before the fade is over: that one plays.
#[test]
fn a_song_picked_during_the_fade_out_plays() {
    let mut app = playing("fade", 3, 60);
    app.fade_stop();
    ticks(&mut app, 0.5);
    app.play_index(2);
    ticks(&mut app, 4.0);
    assert_eq!((app.playlist.current, app.main.state), (2, PlayState::Playing));
}

/// Shuffling, nine of ten songs heard, a song added: those not heard yet still come first.
#[test]
fn adding_a_song_while_shuffling_does_not_start_over() {
    let mut p = Playlist::default();
    p.shuffle = true;
    let song = |i: usize| Entry { title: format!("{i}"), ..Default::default() };
    let mut again = 0;
    for _ in 0..20 {
        p.set((0..10).map(song).collect());
        let mut heard = BTreeSet::from([p.current]);
        for _ in 0..8 {
            assert!(p.next());
            heard.insert(p.current);
        }
        p.append(vec![song(10)]);
        for _ in 0..2 {
            p.next();
            again += usize::from(heard.contains(&p.current));
        }
    }
    assert_eq!(again, 0, "of 40 songs after the added ones, so many had been heard already");
}

/// A preset picked in G-Drop while the music is paused: its name goes away again.
#[test]
fn the_presets_name_goes_away_while_paused() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.wins.get_mut(&Kind::Vis).unwrap().show(true);
    app.key(Kind::Vis, &Key::Named(NamedKey::Space), None);
    app.redraw(Kind::Vis);
    let named = app.drop.name_until.unwrap();
    while Instant::now() < named + Duration::from_millis(300) {
        app.tick();
        if app.drop_animating() { app.mark(Kind::Vis); }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(app.dirty_kinds().contains(&Kind::Vis), "nothing draws G-Drop again after the name's three seconds");
}

/// Songs change by themselves: the list follows the one that plays, as it does with Next.
#[test]
fn the_list_follows_when_a_song_ends_by_itself() {
    let mut app = playing("follow", 30, 2);
    let last = app.pl.top + app.pl.visible_rows() - 1;
    app.play_index(last);
    until(&mut app, "the last one in view", |a| a.playlist.current == last && a.main.state == PlayState::Playing);
    app.pl.reveal(last);
    until(&mut app, "the one after it", |a| a.playlist.current == last + 1);
    ticks(&mut app, 0.3);
    let rows = app.pl.top..app.pl.top + app.pl.visible_rows();
    assert!(rows.contains(&app.playlist.current), "row {} plays, rows {rows:?} show", app.playlist.current);
}

/// A song, then a radio station in the list: when the song ends, the station is tried.
#[test]
fn a_station_after_a_song_is_started() {
    let mut app = playing("station", 1, 3);
    app.playlist.append(vec![Entry::remote("/media/remote/radio/x".into(), "Station".into(), String::new(), None, true)]);
    app.sync_playlist();
    app.line_up();
    until(&mut app, "the song's end", |a| a.main.state == PlayState::Stopped);
    ticks(&mut app, 0.5);
    // (There is no server in this test: trying it says CAN'T OPEN.)
    let tried = app.playlist.current == 1 || app.main.message.as_deref().is_some_and(|m| m.contains("OPEN") || m.contains("PLAY"));
    assert!(tried, "the song ended and nothing followed: row {}, message {:?}", app.playlist.current, app.main.message);
}

/// A half-heard episode that comes up by itself goes on from its place, as it does with Next.
#[test]
fn an_episode_that_follows_by_itself_goes_on_from_its_place() {
    let at = |by_hand: bool| {
        let mut app = playing(if by_hand { "place1" } else { "place2" }, 2, 60);
        app.playlist.entries.iter_mut().for_each(|e| e.spoken = true);
        let key = app.playlist.entries[1].file_key();
        app.places.remember(&key, 40.0);
        if by_hand {
            app.step(true);
        } else {
            app.player.unqueue(); // (lined up before its place was known)
            app.relink(true, Some(1));
            app.seek(58.0);
        }
        until(&mut app, "the second one", |a| a.playlist.current == 1 && a.main.state == PlayState::Playing && a.main.elapsed > 0.1);
        // (Not the place of the one before.)
        until(&mut app, "heard", |a| a.heard_part(&a.player.status()).is_some_and(|(i, _)| i == 1));
        ticks(&mut app, 0.5);
        app.main.elapsed
    };
    let (next, itself) = (at(true), at(false));
    println!("next {next} itself {itself}");
    assert!((next - itself).abs() < 5.0, "with Next it goes on at {next:.0} s, by itself at {itself:.0} s");
}

/// A song that is in the list twice, a row removed, Undo: the row that plays stays the one that plays.
#[test]
fn undo_with_a_song_listed_twice() {
    let mut app = playing("twice", 4, 60);
    let again = app.playlist.entries[0].clone();
    app.playlist.entries[2] = again;
    app.play_index(2);
    until(&mut app, "the third", |a| a.playlist.current == 2 && a.main.state == PlayState::Playing && a.main.elapsed > 0.1);
    app.pl.selected = BTreeSet::from([3]);
    app.menu_action("pl:remove", None);
    assert_eq!(app.playlist.current, 2);
    app.menu_action("pl:undo", None);
    assert_eq!(app.playlist.current, 2, "row 3 plays, and after Undo another row is the current one");
}

/// The library docked under the stack follows when the equalizer is rolled up, like the playlist does.
#[test]
fn rolling_up_moves_every_window_docked_below() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.wins.get_mut(&Kind::Vis).unwrap().show(false);
    let mut y = 100;
    for k in [Kind::Main, Kind::Eq, Kind::Playlist, Kind::Library] {
        app.redraw(k);
        app.wins.get_mut(&k).unwrap().show(true);
        app.wins.get_mut(&k).unwrap().move_to(100, y);
        y = app.rect(k).unwrap().bottom();
    }
    app.toggle_shade(Kind::Eq);
    app.redraw(Kind::Eq);
    let (pl, lib) = (app.rect(Kind::Playlist).unwrap(), app.rect(Kind::Library).unwrap());
    assert_eq!(lib.y - pl.bottom(), 0, "pixels between the playlist and the library docked to it");
}

/// Paused, G-Drop made bigger: its picture stays.
#[test]
fn resizing_g_drop_while_paused_keeps_the_picture() {
    let mut app = playing("gdrop", 1, 60);
    app.wins.get_mut(&Kind::Vis).unwrap().show(true);
    for _ in 0..60 {
        app.redraw(Kind::Vis);
        std::thread::sleep(Duration::from_millis(16));
    }
    app.pause();
    ticks(&mut app, 0.3);
    app.redraw(Kind::Vis);
    let lit = |a: &App| a.drop.engine.out.iter().filter(|p| [**p >> 16, **p >> 8, **p].iter().any(|c| c & 0xFF > 40)).count() as f32 / a.drop.engine.out.len() as f32;
    let before = lit(&app);
    app.drop.width += 25;
    app.redraw(Kind::Vis);
    let after = lit(&app);
    assert!(after > before * 0.5, "{:.0}% of the picture was lit, after the resize {:.1}%", before * 100.0, after * 100.0);
}

fn place(app: &mut App, k: Kind, x: i32, y: i32) {
    app.redraw(k);
    let w = app.wins.get_mut(&k).unwrap();
    w.show(true);
    w.move_to(x, y);
}

/// Repeat, one podcast that was gone on with at 40 s: the second time from its start.
#[test]
fn a_repeated_episode_begins_at_its_start() {
    let mut app = playing("again", 1, 60);
    app.playlist.entries[0].spoken = true;
    app.set_repeat(true);
    let key = app.playlist.entries[0].file_key();
    app.places.remember(&key, 40.0);
    app.play_index(0);
    until(&mut app, "from its place", |a| a.main.state == PlayState::Playing && a.main.elapsed > 40.1);
    let first = app.player.status().track;
    app.seek(57.0);
    until(&mut app, "the second time", |a| a.player.status().track > first);
    ticks(&mut app, 0.5);
    assert!(app.main.elapsed < 20.0, "the second time through it began at {:.0} s", app.main.elapsed);
}

/// The playlist docked at the right of the main window; bigger and smaller again.
#[test]
fn another_size_leaves_the_playlist_at_the_side() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    place(&mut app, Kind::Main, 100, 100);
    let m = app.rect(Kind::Main).unwrap();
    place(&mut app, Kind::Eq, 100, m.bottom());
    place(&mut app, Kind::Playlist, m.right(), 100);
    app.wins.get_mut(&Kind::Library).unwrap().show(false);
    app.wins.get_mut(&Kind::Vis).unwrap().show(false);
    app.menu_action("zoom:in", None);
    app.menu_action("zoom:out", None);
    assert_eq!(app.win(Kind::Playlist).unwrap().pos, (m.right(), 100), "the playlist, which was docked at the right");
}

/// Ctrl and + didn't work, so somebody gave Bigger the key themselves.
#[test]
fn a_key_chosen_with_shift_and_plus_still_works() {
    let mut app = App::new(OutputKind::Null, None).unwrap();
    app.keys = crate::keys::Keys::load([("zoom:in".to_owned(), "Ctrl+Shift+=".to_owned())].into());
    assert_eq!(app.keys.key("zoom:in"), "Ctrl+Shift+=", "kept from before");
    app.modifiers = ModifiersState::CONTROL | ModifiersState::SHIFT;
    app.bare_key = Some(Key::Character("=".into()));
    app.key_in(Kind::Main, &Key::Character("+".into()), Some("+"), None);
    assert_eq!(app.size, 1.1);
}
