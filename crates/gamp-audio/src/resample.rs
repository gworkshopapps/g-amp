//! Sample-rate conversion to the output device's rate (FFT resampler:
//! clean and cheap). Passes audio straight through when rates match.

use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler as _};

const CHUNK: usize = 1024;

pub struct Resampler {
    inner: Option<Fft<f32>>,
    /// Output frames per input frame.
    ratio: f64,
    pending: Vec<f32>,
    out: Vec<f32>,
    /// Frames taken in and given out since the start (or the last reset).
    taken: u64,
    given: u64,
    /// The resampler's own delay still to leave out, so one track's end and
    /// the next one's start meet with no silence between them.
    skip: usize,
}

impl Resampler {
    /// Stereo, `from` Hz to `to` Hz.
    pub fn new(from: u32, to: u32) -> Resampler {
        let inner = (from != to).then(|| Fft::<f32>::new(from as usize, to as usize, CHUNK, 2, FixedSync::Input).expect("resampler"));
        let cap = inner.as_ref().map(|r| r.output_frames_max() * 2).unwrap_or(0);
        let skip = inner.as_ref().map_or(0, |r| r.output_delay());
        Resampler { inner, ratio: to as f64 / from as f64, pending: Vec::new(), out: vec![0.0; cap], taken: 0, given: 0, skip }
    }

    pub fn is_passthrough(&self) -> bool {
        self.inner.is_none()
    }

    /// Feeds interleaved stereo; `emit` gets converted audio as it is ready.
    pub fn push(&mut self, input: &[f32], mut emit: impl FnMut(&[f32])) {
        if self.inner.is_none() {
            emit(input);
            return;
        }
        self.taken += (input.len() / 2) as u64;
        self.pending.extend_from_slice(input);
        self.run(u64::MAX, &mut emit);
    }

    /// Converts the whole chunks waiting, giving out at most `target` frames in all.
    fn run(&mut self, target: u64, emit: &mut impl FnMut(&[f32])) {
        let Some(r) = self.inner.as_mut() else { return };
        let mut used = 0;
        loop {
            let have = (self.pending.len() - used) / 2;
            if have < r.input_frames_next() {
                break;
            }
            let inp = InterleavedSlice::new(&self.pending[used..], 2, have).expect("input");
            let cap = self.out.len() / 2;
            let mut outp = InterleavedSlice::new_mut(&mut self.out, 2, cap).expect("output");
            let (n_in, n_out) = r.process_into_buffer(&inp, &mut outp, None::<&Indexing>).expect("resample");
            used += n_in * 2;
            let from = self.skip.min(n_out);
            self.skip -= from;
            let n = ((n_out - from) as u64).min(target.saturating_sub(self.given)) as usize;
            self.given += n as u64;
            if n > 0 {
                emit(&self.out[from * 2..(from + n) * 2]);
            }
        }
        self.pending.drain(..used);
    }

    /// The rest, at the end of a stream: exactly as long as what went in.
    pub fn flush(&mut self, mut emit: impl FnMut(&[f32])) {
        let target = (self.taken as f64 * self.ratio).round() as u64;
        while self.given < target {
            let Some(need) = self.inner.as_ref().map(|r| r.input_frames_next()) else { return };
            // Silence pushes the last of it out.
            self.pending.resize(need * 2, 0.0);
            self.run(target, &mut emit);
        }
        self.pending.clear();
    }

    /// After a seek, or between tracks: forget what was buffered.
    pub fn reset(&mut self) {
        self.pending.clear();
        (self.taken, self.given) = (0, 0);
        if let Some(r) = self.inner.as_mut() {
            r.reset();
            self.skip = r.output_delay();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_length_and_keeps_the_tone() {
        let mut r = Resampler::new(44100, 48000);
        let input: Vec<f32> = (0..44100).flat_map(|i| {
            let v = (std::f32::consts::TAU * 1000.0 * i as f32 / 44100.0).sin() * 0.5;
            [v, v]
        }).collect();
        let mut out = Vec::new();
        for chunk in input.chunks(2 * 700) {
            r.push(chunk, |o| out.extend_from_slice(o));
        }
        r.flush(|o| out.extend_from_slice(o));
        let frames = out.len() / 2;
        assert_eq!(frames, 48000);
        // Count zero crossings in the middle: 1 kHz stays 1 kHz.
        let mid = &out[20000..20000 + 48000 / 2 * 2];
        let left: Vec<f32> = mid.iter().step_by(2).copied().collect();
        let crossings = left.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((crossings as i64 - 500).abs() <= 3, "{crossings}");
    }

    #[test]
    fn same_rate_passes_through() {
        let mut r = Resampler::new(48000, 48000);
        assert!(r.is_passthrough());
        let mut out = Vec::new();
        r.push(&[0.1, 0.2], |o| out.extend_from_slice(o));
        assert_eq!(out, vec![0.1, 0.2]);
    }

    /// An album cut into tracks: the halves join as if never cut.
    #[test]
    fn tracks_join_with_no_gap() {
        let sine = |i: usize, rate: f32| (std::f32::consts::TAU * 440.0 * i as f32 / rate).sin() * 0.5;
        let input: Vec<f32> = (0..44100).flat_map(|i| [sine(i, 44100.0); 2]).collect();
        let cut = 20011;
        let mut r = Resampler::new(44100, 48000);
        let mut out = Vec::new();
        for half in [&input[..cut * 2], &input[cut * 2..]] {
            for chunk in half.chunks(2 * 1152) {
                r.push(chunk, |o| out.extend_from_slice(o));
            }
            r.flush(|o| out.extend_from_slice(o));
            r.reset();
        }
        assert!((out.len() as i64 / 2 - 48000).abs() <= 1, "{}", out.len() / 2);
        // In step with the tone right up to the cut and from it on (the few
        // frames at the hard edge itself ring a little).
        let join = (cut as f64 * 48000.0 / 44100.0) as usize;
        for i in join - 2000..join + 2000 {
            let want = sine(i, 48000.0);
            let slack = if i.abs_diff(join) < 8 { 0.25 } else { 0.06 };
            assert!((out[i * 2] - want).abs() < slack, "frame {i} ({} from the join): {} for {want}", i as i64 - join as i64, out[i * 2]);
        }
    }
}
