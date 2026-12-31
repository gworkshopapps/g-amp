//! From the second round of reading (December 30, 2026): what the sound card gets, sample by sample.
use super::*;

/// A loud bass note, as far as it goes; `at(block)` turns something before each block of 20 ms.
fn steepest(blocks: usize, mut at: impl FnMut(&Shared, usize)) -> f32 {
    let shared = Arc::new(Shared::new());
    shared.set_volume(1.0);
    shared.paused.store(false, Ordering::Relaxed);
    let (mut tx, ring) = rtrb::RingBuffer::<f32>::new(1 << 20);
    for i in 0..200_000 {
        let v = 0.5 * (std::f32::consts::TAU * 60.0 * i as f32 / 48000.0).sin();
        tx.push(v).unwrap();
        tx.push(v).unwrap();
    }
    let (analysis, _rx) = rtrb::RingBuffer::<f32>::new(16);
    let mut tap = Tap { shared: shared.clone(), ring, analysis, limiter: Limiter::new(48000), eq: crate::eq::Equalizer::new(48000, Default::default()), flowing: false };
    let (mut last, mut most) = (0f32, 0f32);
    for b in 0..blocks {
        at(&shared, b);
        let mut out = [0f32; 2048];
        tap.fill(&mut out, 2);
        for s in out.iter().step_by(2) {
            if b > 0 { most = most.max((s - last).abs()); }
            last = *s;
        }
    }
    most
}

/// The volume slider dragged down over half a second, and the balance: no crackle.
#[test]
fn the_volume_slider_does_not_crackle() {
    let plain = steepest(60, |_, _| {});
    let drag = steepest(60, |s, b| s.set_volume(if b < 20 { 1.0 } else { (1.0 - (b - 20) as f32 * 0.04).max(0.3) }));
    assert!(drag < plain * 3.0, "steps of {drag:.3} between two samples; the note alone has {plain:.3}");
}

/// Pause and Play in the middle of a note: no click.
#[test]
fn pause_does_not_click() {
    let plain = steepest(60, |_, _| {});
    let most = steepest(60, |s, b| s.paused.store(b % 7 == 6, Ordering::Relaxed));
    assert!(most < plain * 3.0, "a step of {most:.3} between two samples; the note alone has {plain:.3}");
}
