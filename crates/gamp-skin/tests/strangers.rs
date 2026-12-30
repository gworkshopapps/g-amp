//! Skins as strangers make them: hostile, damaged and old.
use gamp_skin::Skin;
use std::io::{Cursor, Write};

fn wsz(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (n, d) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        z.write_all(d).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn stored(name: &[u8], data: &[u8], crc: u32) -> Vec<u8> {
    let (n, s) = ((name.len() as u16).to_le_bytes(), (data.len() as u32).to_le_bytes());
    let mid = [&crc.to_le_bytes()[..], &s, &s, &n, &[0, 0]].concat();
    let mut out = [&b"PK\x03\x04\x0a\0\0\0\0\0\0\0\0\0"[..], &mid, name, data].concat();
    let at = out.len() as u32;
    let cd = [&b"PK\x01\x02\x14\0\x0a\0\0\0\0\0\0\0\0\0"[..], &mid, &[0; 6], &[0; 4], &0u32.to_le_bytes(), name].concat();
    out.extend(&cd);
    out.extend([&b"PK\x05\x06\0\0\0\0\x01\0\x01\0"[..], &(cd.len() as u32).to_le_bytes(), &at.to_le_bytes(), &[0, 0]].concat());
    out
}

fn bmp(w: i32, h: i32, data: usize) -> Vec<u8> {
    let mut b = b"BM\0\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0".to_vec();
    b.extend(w.to_le_bytes());
    b.extend(h.to_le_bytes());
    b.extend(b"\x01\0\x18\0");
    b.extend([0; 24]);
    b.resize(54 + data, 200);
    b
}

#[test]
fn a_gen_sheet_with_no_width() {
    let base = Skin::default_skin();
    // (With a good one beside it: alone, it's no skin.)
    let s = Skin::from_wsz(&wsz(&[("gen.bmp", &bmp(0, 200, 0)), ("main.bmp", &bmp(4, 1, 12))]), &base).unwrap();
    assert!(s.gen_letter('A', true).is_some(), "the default skin's letters");
    assert!(Skin::from_wsz(&wsz(&[("gen.bmp", &bmp(0, 200, 0))]), &base).is_err());
}

#[test]
fn a_damaged_or_oddly_named_text_file_does_not_refuse_the_skin() {
    let base = Skin::default_skin();
    // crc32("hi") = 0xd8932aac
    for (name, crc) in [(&b"pledit.txt"[..], 0xd8932aac), (b"pledit.txt", 1)] {
        assert!(Skin::from_wsz(&stored(name, b"hi", crc), &base).is_ok(), "checksum {crc:x}");
    }
}

#[test]
fn a_picture_a_few_bytes_short_is_still_used() {
    let base = Skin::default_skin();
    let row = (275 * 3 + 3) / 4 * 4;
    let s = Skin::from_wsz(&wsz(&[("main.bmp", &bmp(275, 116, row * 116 - 2))]), &base).unwrap();
    assert_eq!(s.sheet("MAIN").unwrap().get_pixel(100, 50).0, [200, 200, 200, 255], "default skin's picture shown instead");
}

#[test]
fn a_tiny_file_does_not_fill_the_memory() {
    let mut png = Cursor::new(Vec::new());
    image::GrayImage::new(4096, 4096).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let z = wsz(&["main.png", "text.png", "titlebar.png"].map(|n| (n, png.get_ref().as_slice())));
    let s = Skin::from_wsz(&z, &Skin::default_skin()).unwrap();
    let big = ["MAIN", "TEXT", "TITLEBAR"].iter().filter(|n| s.sheet(n).unwrap().width() == 4096).count();
    assert_eq!(big, 1, "{} bytes", z.len());
}

#[test]
fn a_zip_that_is_not_a_skin_is_refused() {
    let r = Skin::from_wsz(&wsz(&[("01 Song.mp3", b"music")]), &Skin::default_skin());
    assert!(r.is_err(), "taken for a skin");
}
