//! A play finished while an earlier one is still being sent over a network that hangs, then Gamp is closed.
use gamp_core::scrobble::{Scrobbler, Service, Track};
use std::time::Duration;

#[test]
fn a_play_is_on_disk_while_another_is_being_sent() {
    // Everything goes to a "network" that takes connections and says nothing.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", l.local_addr().unwrap());
    unsafe { std::env::set_var("HTTPS_PROXY", &proxy); std::env::set_var("ALL_PROXY", &proxy); }
    std::thread::spawn(move || { let held: Vec<_> = l.incoming().collect(); drop(held); });
    let dir = std::env::temp_dir().join(format!("gamp-rv2-scrobble-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let s = Scrobbler::new(&dir);
    s.set_services(vec![Service::ListenBrainz { token: "t".into() }]);
    let t = |n: &str| Track { artist: "A".into(), title: n.into(), ..Default::default() };
    s.played(&t("First"), 1);
    std::thread::sleep(Duration::from_millis(700));
    s.played(&t("Second"), 2);
    std::thread::sleep(Duration::from_secs(2));
    // Gamp is closed here: what isn't in the file is gone.
    let kept = std::fs::read_to_string(dir.join("scrobble-queue.json")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(kept.contains("First"), "control: {kept}");
    assert!(kept.contains("Second"), "only this is kept: {kept}");
}
