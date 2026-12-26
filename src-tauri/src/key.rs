//! Finds the musical key of a track from its sound, for tracks whose tags have none.
//!
//! It measures how strongly each of the 12 notes sounds between 65 Hz and 1 kHz, then picks the major
//! or minor key whose notes fit best. No model and no tuned data: the weights below are plain music
//! theory (root and fifth strongest, then the third, then the other notes of the scale).

use crate::beats::RATE;
use realfft::RealFftPlanner;
use std::f64::consts::PI;

/// 0.74 s: long enough to tell neighbouring notes apart down to 65 Hz.
const FFT: usize = 16_384;
/// C2, as a MIDI note, and the four octaves from there.
const LOWEST: f64 = 36.0;
const BINS: usize = 4 * 12 * PER_NOTE;
/// Three measuring points per note, so a slightly mistuned track still counts.
const PER_NOTE: usize = 3;
const MAJOR: [f64; 12] = [1.0, 0.0, 0.5, 0.0, 0.8, 0.5, 0.0, 0.9, 0.0, 0.5, 0.0, 0.4];
const MINOR: [f64; 12] = [1.0, 0.0, 0.5, 0.8, 0.0, 0.5, 0.0, 0.9, 0.4, 0.0, 0.5, 0.2];
/// Dance music is mostly minor, which settles close calls.
const MINOR_BONUS: f64 = 0.1;
/// How well the best key must fit (1 is perfect). On 187 tracks with Serato keys this drops the least
/// clear fifth, and raises the share that mixes well with Serato's key from 87% to 94%.
const MIN_FIT: f64 = 0.75;
/// Names as Serato writes them.
const MAJOR_NAMES: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
const MINOR_NAMES: [&str; 12] = ["Cm", "C#m", "Dm", "Ebm", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "Bbm", "Bm"];

/// Average 0, spread 1.
fn even(v: [f64; 12]) -> [f64; 12] {
    let mean = v.iter().sum::<f64>() / 12.0;
    let spread = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / 12.0).sqrt();
    v.map(|x| if spread > 0.0 { (x - mean) / spread } else { 0.0 })
}

/// How strongly each note sounds, C first; `None` for silence or a very short track.
fn notes(x: &[f32]) -> Option<[f64; 12]> {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> = (0..FFT).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / FFT as f64).cos()) as f32).collect();
    let (mut frame, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
    // Triangles around each measuring point, as (first FFT bin, weights).
    let step = RATE as f64 / FFT as f64;
    let filters: Vec<(usize, Vec<f64>)> = (0..BINS)
        .map(|b| {
            let hz = 440.0 * 2f64.powf((LOWEST + b as f64 / PER_NOTE as f64 - 69.0) / 12.0);
            let width = (hz * (2f64.powf(1.0 / 36.0) - 1.0)).max(step);
            let first = ((hz - width) / step).ceil() as usize;
            let w: Vec<f64> = (first..=((hz + width) / step) as usize).map(|k| 1.0 - (k as f64 * step - hz).abs() / width).collect();
            let sum: f64 = w.iter().sum();
            (first, w.into_iter().map(|v| v / sum).collect())
        })
        .collect();
    let mut total = [0.0f64; 12 * PER_NOTE];
    for part in x.chunks_exact(FFT) {
        for (f, (a, w)) in frame.iter_mut().zip(part.iter().zip(&window)) {
            *f = a * w;
        }
        fft.process(&mut frame, &mut spec).expect("buffer sizes match");
        let level: Vec<f64> = filters
            .iter()
            .map(|(first, w)| w.iter().zip(&spec[*first..]).map(|(w, c)| w * c.norm() as f64).sum::<f64>().sqrt())
            .collect();
        // Keep only what stands out from the two notes either side: notes, not drums.
        let clear: Vec<f64> = (0..BINS as isize)
            .map(|b| {
                let near: f64 = (b - 6..=b + 6).map(|i| level[i.clamp(0, BINS as isize - 1) as usize]).sum();
                (level[b as usize] - near / 13.0).max(0.0)
            })
            .collect();
        // Every moment counts the same, loud or quiet.
        let size = clear.iter().map(|v| v * v).sum::<f64>().sqrt();
        if size > 1e-6 {
            clear.iter().enumerate().for_each(|(b, v)| total[b % total.len()] += v / size);
        }
    }
    let n = total.len();
    let out = std::array::from_fn(|i| {
        let b = i * PER_NOTE;
        total[b] + 0.5 * total[(b + 1) % n] + 0.5 * total[(b + n - 1) % n]
    });
    (total.iter().sum::<f64>() > 0.0).then_some(out)
}

/// The key of mono sound at [`RATE`], such as `F#m` or `Ab`; `None` when no key is clear.
pub fn find(x: &[f32]) -> Option<&'static str> {
    let heard = even(notes(x)?);
    let (major, minor) = (even(MAJOR), even(MINOR));
    let fit = |shape: &[f64; 12], root: usize| (0..12).map(|i| heard[(root + i) % 12] * shape[i]).sum::<f64>() / 12.0;
    (0..12)
        .flat_map(|r| [(fit(&major, r), MAJOR_NAMES[r]), (fit(&minor, r) + MINOR_BONUS, MINOR_NAMES[r])])
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .filter(|(fit, _)| *fit >= MIN_FIT)
        .map(|(_, name)| name)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::Path;

    /// Chords, each a list of MIDI notes, one second each, with a few overtones.
    pub fn chords(rate: u32, chords: &[[i32; 3]], rounds: usize) -> Vec<f32> {
        (0..rounds * chords.len() * rate as usize)
            .map(|i| {
                let t = i as f64 / rate as f64;
                let chord = chords[i / rate as usize % chords.len()];
                chord
                    .iter()
                    .flat_map(|n| (1..4).map(move |h| (440.0 * 2f64.powf((*n as f64 - 69.0) / 12.0) * h as f64, 0.1 / h as f64)))
                    .map(|(hz, a)| a * (2.0 * PI * hz * t).sin())
                    .sum::<f64>() as f32
            })
            .collect()
    }

    /// i, iv, v in minor or I, IV, V in major on a root (MIDI).
    fn progression(root: i32, minor: bool) -> Vec<[i32; 3]> {
        let third = if minor { 3 } else { 4 };
        [0, 5, 7, 0].map(|d| [root + d, root + d + third, root + d + 7]).into()
    }

    #[test]
    fn finds_every_major_and_minor_key() {
        for i in 0..12 {
            let at = |minor| find(&chords(RATE, &progression(48 + i, minor), 3));
            assert_eq!(at(false), Some(MAJOR_NAMES[i as usize]));
            assert_eq!(at(true), Some(MINOR_NAMES[i as usize]));
        }
    }

    #[test]
    fn silence_and_short_sounds_have_no_key() {
        assert_eq!(find(&[]), None);
        assert_eq!(find(&vec![0.0; RATE as usize * 5]), None);
        assert_eq!(find(&vec![0.5; 100]), None);
        // All 12 notes equally: no key.
        let every: Vec<[i32; 3]> = (48..60).map(|n| [n, n + 4, n + 8]).collect();
        assert_eq!(find(&chords(RATE, &every, 2)), None);
    }

    /// Compares with the key tags of real music (read-only):
    /// `TORNAMESA_KEYS_CHECK=<folder> cargo test --release real_keys -- --nocapture`.
    #[test]
    fn real_keys_match_the_tags() {
        use rayon::prelude::*;
        let Ok(folder) = std::env::var("TORNAMESA_KEYS_CHECK") else { return };
        let place = |k: &str| {
            let find = |names: &[&str; 12]| names.iter().position(|n| *n == k).map(|p| p as i32);
            find(&MAJOR_NAMES).map(|r| (r, false)).or(find(&MINOR_NAMES).map(|r| (r, true)))
        };
        let started = std::time::Instant::now();
        let found: Vec<_> = crate::tracks::list_files(Path::new(&folder))
            .par_iter()
            .filter_map(|p| {
                let tag = place(&crate::serato::read_file_tags(p).key?)?;
                let (_, sound) = crate::waveform::analyse_with_sound(p, true).ok()?;
                Some((tag, find(&sound).and_then(place)))
            })
            .collect();
        let tagged = found.len();
        let found: Vec<_> = found.into_iter().filter_map(|(a, b)| Some((a, b?))).collect();
        let same = found.iter().filter(|(a, b)| a == b).count();
        // Neighbours on the Camelot wheel: a fifth apart, or relative major and minor.
        let mixes = |a: (i32, bool), b: (i32, bool)| {
            let wheel = |(r, minor): (i32, bool)| (r + if minor { 3 } else { 0 }) * 7 % 12;
            let d = (wheel(a) - wheel(b)).rem_euclid(12);
            if a.1 == b.1 { matches!(d, 0 | 1 | 11) } else { d == 0 }
        };
        let good = found.iter().filter(|(a, b)| mixes(*a, *b)).count();
        eprintln!("{tagged} tracks with a key tag, key found for {}: same key {same}, mixes well {good}; {:.0} s", found.len(), started.elapsed().as_secs_f64());
    }
}
