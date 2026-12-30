//! What the equalizer does on the thread that calls it (in Gamp: the sound card's).
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
thread_local!(static N: Cell<(u32, u32)> = const { Cell::new((0, 0)) });
struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { let _ = N.try_with(|n| n.set((n.get().0 + 1, n.get().1))); unsafe { System.alloc(l) } }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { let _ = N.try_with(|n| n.set((n.get().0, n.get().1 + 1))); unsafe { System.dealloc(p, l) } }
}
#[global_allocator]
static A: Counting = Counting;

#[test]
fn an_equalizer_change_takes_no_memory_in_the_callback() {
    use gamp_audio::eq::{Equalizer, EqSettings};
    let mut eq = Equalizer::new(48000, EqSettings::default());
    let before = N.get();
    let mut s = EqSettings::default();
    s.bands[0] = 6.0;
    eq.set(s); // as `Tap::fill` does
    let after = N.get();
    println!("{} allocations, {} frees", after.0 - before.0, after.1 - before.1);
    assert_eq!(before, after);
}

/// On, off, on again: the filters start with what they held when they were left.
#[test]
fn turning_the_equalizer_on_again_does_not_click() {
    use gamp_audio::eq::{Equalizer, EqSettings};
    let mut s = EqSettings::default();
    s.bands = [6.0, 4.0, 2.0, 0.0, 0.0, 0.0, 2.0, 4.0, 4.0, 4.0]; // like "Rock"
    let mut eq = Equalizer::new(48000, s);
    let mut loud: Vec<f32> = (0..48000 / 4 * 2).map(|i| (std::f32::consts::TAU * 60.0 * (i / 2) as f32 / 48000.0).sin() * 0.5).collect();
    eq.process(&mut loud);
    eq.set(EqSettings { on: false, ..s });
    eq.process(&mut vec![0.0; 48000 * 20]); // ten silent seconds
    eq.set(s);
    let mut quiet = vec![0.0f32; 4800];
    eq.process(&mut quiet);
    let peak = quiet.iter().fold(0f32, |a, v| a.max(v.abs()));
    println!("peak {peak:.3} out of silence");
    assert!(peak < 0.001, "{peak}");
}
