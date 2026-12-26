//! One loaded song: the decoded sound, its beat grid and, once separated, its stems.
//! The engine reads it while another thread is still adding stems.
use crate::grid::Grid;
use std::sync::OnceLock;

pub type Frame = [i16; 2];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stem {
    Vocals,
    Drums,
    Bass,
    Other,
}

/// Vocals, drums and bass. "Other" is what is left of the song, so the four always add up to it.
pub type Parts = [Frame; 3];

/// Frames per block of stems: about 10 seconds.
pub const BLOCK: usize = 448 << 10;

pub struct Track {
    pub rate: u32,
    grid: OnceLock<Grid>,
    sound: Vec<Frame>,
    stems: Vec<OnceLock<Box<[Parts]>>>,
}

impl Track {
    /// An empty grid means "not known yet": see [`Track::set_grid`].
    pub fn new(rate: u32, sound: Vec<Frame>, grid: Grid) -> Self {
        let known = OnceLock::new();
        if !grid.is_empty() {
            let _ = known.set(grid);
        }
        let stems = (0..sound.len().div_ceil(BLOCK)).map(|_| OnceLock::new()).collect();
        Track { rate, grid: known, sound, stems }
    }

    pub fn grid(&self) -> Option<&Grid> {
        self.grid.get()
    }

    /// Adds the grid of a song that was loaded without one, also while it plays.
    pub fn set_grid(&self, grid: Grid) -> bool {
        !grid.is_empty() && self.grid.set(grid).is_ok()
    }

    pub fn sound(&self) -> &[Frame] {
        &self.sound
    }

    pub fn len(&self) -> usize {
        self.sound.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sound.is_empty()
    }

    pub fn blocks(&self) -> usize {
        self.stems.len()
    }

    pub fn has_stems(&self, block: usize) -> bool {
        self.stems.get(block).is_some_and(|b| b.get().is_some())
    }

    /// Adds the stems of one block. A block that is already there, or has the wrong length, is refused.
    pub fn add_stems(&self, block: usize, parts: Box<[Parts]>) -> bool {
        let want = self.sound.len().saturating_sub(block * BLOCK).min(BLOCK);
        parts.len() == want && self.stems.get(block).is_some_and(|b| b.set(parts).is_ok())
    }

    /// One frame with each stem at its own volume; silence outside the song. Where stems are not
    /// ready the whole song plays at the loudest stem's volume, so muting everything still mutes.
    #[inline]
    pub fn frame(&self, i: i64, volume: &[f32; 4]) -> [f32; 2] {
        let Some(&[l, r]) = usize::try_from(i).ok().and_then(|i| self.sound.get(i)) else { return [0.0; 2] };
        let (l, r) = (l as f32 / 32_768.0, r as f32 / 32_768.0);
        let other = volume[3];
        if volume.iter().all(|v| *v == other) {
            return [l * other, r * other];
        }
        let i = i as usize;
        let Some(parts) = self.stems[i / BLOCK].get() else {
            let v = volume.iter().fold(0.0f32, |a, b| a.max(*b));
            return [l * v, r * v];
        };
        let mut out = [l * other, r * other];
        for (part, v) in parts[i % BLOCK].iter().zip(volume) {
            let v = (v - other) / 32_768.0;
            out[0] += part[0] as f32 * v;
            out[1] += part[1] as f32 * v;
        }
        out
    }
}

/// Windowed-sinc interpolation between frames: `TAPS` neighbours, `STEPS` positions in between.
pub struct Interpolator(Vec<[f32; TAPS]>);
const TAPS: usize = 16;
const STEPS: usize = 512;

impl Default for Interpolator {
    fn default() -> Self {
        let row = |step: usize| {
            let t = step as f64 / STEPS as f64;
            let mut w = [0.0f64; TAPS];
            for (k, w) in w.iter_mut().enumerate() {
                let x = k as f64 - (TAPS / 2 - 1) as f64 - t;
                let sinc = if x.abs() < 1e-12 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                let u = x / (TAPS / 2) as f64;
                *w = if u.abs() < 1.0 { sinc * (0.42 + 0.5 * (std::f64::consts::PI * u).cos() + 0.08 * (2.0 * std::f64::consts::PI * u).cos()) } else { 0.0 };
            }
            let sum: f64 = w.iter().sum();
            w.map(|w| (w / sum) as f32)
        };
        Interpolator((0..=STEPS).map(row).collect())
    }
}

impl Interpolator {
    #[inline]
    pub fn read(&self, track: &Track, at: f64, volume: &[f32; 4]) -> [f32; 2] {
        let whole = at.floor();
        let weights = &self.0[((at - whole) * STEPS as f64).round() as usize];
        let first = whole as i64 - (TAPS / 2 - 1) as i64;
        let mut out = [0.0; 2];
        // Nearly always all neighbours are inside the song and in one block of stems: the short way.
        let range = usize::try_from(first).ok().map(|f| f..f + TAPS);
        let near = range.clone().and_then(|r| track.sound.get(r)).and_then(|n| <&[Frame; TAPS]>::try_from(n).ok());
        if let (Some(near), Some(range)) = (near, range) {
            let [v, d, b, other] = *volume;
            if v == other && d == other && b == other {
                for (f, w) in near.iter().zip(weights) {
                    out[0] += f[0] as f32 * w;
                    out[1] += f[1] as f32 * w;
                }
                return out.map(|x| x * other / 32_768.0);
            }
            let at = range.start % BLOCK;
            let parts = track.stems[range.start / BLOCK].get().and_then(|p| p.get(at..at + TAPS)).and_then(|p| <&[Parts; TAPS]>::try_from(p).ok());
            if let Some(parts) = parts {
                let gain = [v - other, d - other, b - other];
                for ((f, p), w) in near.iter().zip(parts).zip(weights) {
                    for (side, out) in out.iter_mut().enumerate() {
                        let x = f[side] as f32 * other + p[0][side] as f32 * gain[0] + p[1][side] as f32 * gain[1] + p[2][side] as f32 * gain[2];
                        *out += x * w;
                    }
                }
                return out.map(|x| x / 32_768.0);
            }
        }
        for (k, w) in weights.iter().enumerate() {
            let f = track.frame(first + k as i64, volume);
            out[0] += f[0] * w;
            out[1] += f[1] * w;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        let sound = (0..BLOCK + 10).map(|i| [(i % 1000) as i16 * 10, -100]).collect();
        Track::new(44_100, sound, Grid::default())
    }

    #[test]
    fn stems_add_up_to_the_song_and_can_be_muted() {
        let t = track();
        assert!(!t.add_stems(1, vec![[[0; 2]; 3]; 11].into()), "wrong length");
        assert!(t.add_stems(1, vec![[[7, 1], [20, 2], [30, 3]]; 10].into()));
        assert!(!t.add_stems(1, vec![[[0; 2]; 3]; 10].into()), "already there");
        let i = BLOCK as i64 + 3;
        let whole = t.frame(i, &[1.0; 4]);
        let solo = |s: Stem| std::array::from_fn(|k| if k == s as usize { 1.0 } else { 0.0 });
        let parts = [Stem::Vocals, Stem::Drums, Stem::Bass, Stem::Other].map(|s| t.frame(i, &solo(s)));
        assert!((parts.iter().map(|p| p[0]).sum::<f32>() - whole[0]).abs() < 1e-6);
        assert!((parts[0][0] * 32_768.0 - 7.0).abs() < 1e-3);
    }

    #[test]
    fn without_stems_the_song_still_plays_and_mutes() {
        let t = track();
        assert_eq!(t.frame(5, &[0.0, 1.0, 1.0, 1.0]), t.frame(5, &[1.0; 4]));
        assert_eq!(t.frame(5, &[0.0; 4]), [0.0; 2]);
        assert_eq!((t.frame(-1, &[1.0; 4]), t.frame(1 << 40, &[1.0; 4])), ([0.0; 2], [0.0; 2]));
    }

    #[test]
    fn reading_between_frames_is_clean() {
        let hz = 5_000.0;
        let wave = |at: f64| (at * hz * std::f64::consts::TAU / 44_100.0).sin() * 0.5;
        let t = Track::new(44_100, (0..4000).map(|i| [(wave(i as f64) * 32_768.0).round() as i16; 2]).collect(), Grid::default());
        let read = Interpolator::default();
        let worst = (0..3000).map(|i| 100.0 + i as f64 * 1.0371).map(|at| (read.read(&t, at, &[1.0; 4])[0] as f64 - wave(at)).abs()).fold(0.0, f64::max);
        assert!(worst < 0.002, "{worst}");
    }
}
