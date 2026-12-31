//! The old settings, on a disk too full for all of them; then there is room again. (A small disk image, macOS.)
#![cfg(target_os = "macos")]
use std::process::Command;

#[test]
fn a_full_disk_does_not_lose_the_old_settings() {
    let root = std::env::temp_dir().join(format!("gamp-fixes-disk-{}", std::process::id()));
    let (img, vol) = (root.join("d.dmg"), root.join("vol"));
    std::fs::create_dir_all(&vol).unwrap();
    let run = |a: &[&str]| { let o = Command::new("hdiutil").args(a).output().unwrap(); assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr)); };
    run(&["create", "-size", "8m", "-fs", "HFS+", "-volname", "gampfx1", img.to_str().unwrap()]);
    run(&["attach", "-nobrowse", "-mountpoint", vol.to_str().unwrap(), img.to_str().unwrap()]);
    let old = vol.join("rocks.winamphub.player");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("accounts.json"), vec![b' '; 200_000]).unwrap();
    std::fs::write(old.join("library.json"), vec![b' '; 2_000_000]).unwrap();
    // Everything else on the disk, down to some 100 KB.
    let mut filler = std::fs::File::create(vol.join("filler")).unwrap();
    use std::io::Write;
    while filler.write_all(&[1; 65536]).and_then(|_| filler.sync_all()).is_ok() {}
    drop(filler);
    let new = vol.join("co.fillinthe.gamp");
    gamp_core::adopt_old_data(&new);
    let made = new.exists();
    std::fs::remove_file(vol.join("filler")).unwrap();
    gamp_core::adopt_old_data(&new); // the next start, with room
    let missing: Vec<_> = ["accounts.json", "library.json"].into_iter().filter(|n| !new.join(n).exists()).collect();
    let _ = Command::new("hdiutil").args(["detach", "-force", vol.to_str().unwrap()]).output();
    let _ = std::fs::remove_dir_all(&root);
    assert!(missing.is_empty(), "never brought over: {missing:?} (new folder made on the full disk: {made})");
}
