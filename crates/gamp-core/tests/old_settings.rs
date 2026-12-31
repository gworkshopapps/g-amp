//! Settings from the app's old name: one file that can't be copied.
#[cfg(unix)]
#[test]
fn one_bad_file_does_not_lose_the_old_settings() {
    let root = std::env::temp_dir().join(format!("gamp-rv2-adopt-{}", std::process::id()));
    let (old, new) = (root.join("rocks.winamphub.player"), root.join("co.fillinthe.gamp"));
    std::fs::create_dir_all(old.join("skins")).unwrap();
    // A link to a file that is gone.
    std::os::unix::fs::symlink("/no/such/file", old.join("skins/gone.wsz")).unwrap();
    let names: Vec<String> = ["accounts.json", "config.json", "library.json", "spotify-tokens.json", "podcasts.json", "radio.json", "zz.json"].map(String::from).into();
    for n in &names { std::fs::write(old.join(n), b"[]").unwrap(); }
    gamp_core::adopt_old_data(&new);
    gamp_core::adopt_old_data(&new); // the next start
    let missing: Vec<_> = names.iter().filter(|n| !new.join(n).exists()).collect();
    let _ = std::fs::remove_dir_all(&root);
    assert!(missing.is_empty(), "never brought over: {missing:?}");
}
