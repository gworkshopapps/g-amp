//! From the fourth round of reading (December 31, 2026): the folder library.
use super::*;

/// A second of MP3 with these ID3v2.3 text frames.
fn mp3(tags: &[(&str, &str)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (id, v) in tags {
        body.extend(id.as_bytes());
        body.extend((v.len() as u32 + 1).to_be_bytes());
        body.extend([0, 0, 0]);
        body.extend(v.as_bytes());
    }
    let n = body.len() as u32;
    let mut f = b"ID3\x03\0\0".to_vec();
    f.extend([(n >> 21) as u8 & 0x7f, (n >> 14) as u8 & 0x7f, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]);
    f.extend(body);
    let mut frame = vec![0u8; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
    f.extend(frame.repeat(40));
    f
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("gamp-round4-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The drive let a file be listed but not read, once (a share that hiccuped).
#[cfg(unix)]
#[test]
fn a_song_that_couldnt_be_read_once_gets_its_name_at_the_next_scan() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir("unread");
    let f = d.join("track01.mp3");
    std::fs::write(&f, mp3(&[("TIT2", "Real Title"), ("TPE1", "Band")])).unwrap();
    let st = Arc::new(Mutex::new(State { tracks: HashMap::new(), status: Status::default() }));
    let title = || st.lock().unwrap().tracks.values().next().unwrap().title.clone();
    // Control: read in one go.
    scan(&st, &[d.clone()]);
    assert_eq!(title(), "Real Title");
    st.lock().unwrap().tracks.clear();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0)).unwrap();
    scan(&st, &[d.clone()]);
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
    for _ in 0..3 {
        scan(&st, &[d.clone()]);
    }
    let got = title();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(got, "Real Title", "readable again, scanned three times");
}

/// An album on two discs.
#[tokio::test]
async fn an_album_on_two_discs_is_listed_in_order() {
    store::init(std::env::temp_dir().join(format!("gamp-core-links-{}", std::process::id())), None);
    let d = dir("discs");
    for (disc, no) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
        let tags = [("TIT2", format!("D{disc}T{no}")), ("TPE1", "Band".into()), ("TALB", "Live round4".into()), ("TRCK", no.to_string()), ("TPOS", format!("{disc}/2"))];
        std::fs::write(d.join(format!("{disc}-0{no}.mp3")), mp3(&tags.each_ref().map(|(k, v)| (*k, v.as_str())))).unwrap();
    }
    scan(&state().await, &[d.clone()]);
    let l = crate::catalog::browse("local", "audio").await.unwrap();
    let _ = std::fs::remove_dir_all(&d);
    let got: Vec<String> = l.items.into_iter().filter(|i| i.album == "Live round4").map(|i| i.title).collect();
    assert_eq!(got, ["D1T1", "D1T2", "D2T1", "D2T2"]);
}

/// One disc; only some of its songs say so.
#[tokio::test]
async fn an_album_where_only_some_songs_name_the_disc() {
    tokio::time::timeout(std::time::Duration::from_secs(60), async {
        store::init(std::env::temp_dir().join(format!("gamp-core-links-{}", std::process::id())), None);
        let d = dir("disc");
        for no in 1..=4 {
            let n = no.to_string();
            let mut tags = vec![("TIT2", format!("T{no}")), ("TPE1", "Band".into()), ("TALB", "Partly fx5".into()), ("TRCK", n)];
            if no == 1 || no == 3 {
                tags.push(("TPOS", "1/1".into()));
            }
            let tags: Vec<(&str, &str)> = tags.iter().map(|(k, v)| (*k, v.as_str())).collect();
            std::fs::write(d.join(format!("{no}.mp3")), mp3(&tags)).unwrap();
        }
        scan(&state().await, &[d.clone()]);
        let l = crate::catalog::browse("local", "audio").await.unwrap();
        let _ = std::fs::remove_dir_all(&d);
        let got: Vec<String> = l.items.into_iter().filter(|i| i.album == "Partly fx5").map(|i| i.title).collect();
        assert_eq!(got, ["T1", "T2", "T3", "T4"]);
    })
    .await
    .unwrap();
}
