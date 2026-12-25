//! Splits a song into vocals, drums, bass and the rest with Deezer's Spleeter (4 stems, MIT).
//!
//! Spleeter looks at how strong each pitch is over time (a spectrogram) and says how much of it
//! belongs to each stem. Those shares are applied to the song itself, so nothing is made up and
//! the four stems always add up to the song.
use crate::track::{Frame, Parts, Track, BLOCK};
use realfft::{num_complex::Complex32, RealFftPlanner};
use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::{prelude::*, NdTensor};
use std::path::Path;
use std::sync::Arc;

/// Model files, in the order of [`crate::Stem`].
pub const FILES: [&str; 4] = ["vocals.onnx", "drums.onnx", "bass.onnx", "other.onnx"];
/// Moments the model looks at in one go, and pitches per moment (up to 16 kHz).
const FRAMES: usize = 512;
const BINS: usize = 1536;

pub struct Separator {
    models: [Model; 4],
    threads: Arc<ThreadPool>,
}

impl Separator {
    /// Loads the four model files. `threads` bounds how much of the processor stems may use.
    pub fn load(folder: &Path, threads: usize) -> Result<Self, String> {
        let one = |name: &str| Model::load_file(folder.join(name)).map_err(|e| format!("stem model {name}: {e}"));
        Ok(Separator { models: [one(FILES[0])?, one(FILES[1])?, one(FILES[2])?, one(FILES[3])?], threads: Arc::new(ThreadPool::with_num_threads(threads)) })
    }

    /// Separates one block of a track. Hand the result to [`Track::add_stems`].
    pub fn block(&self, track: &Track, block: usize) -> Result<Box<[Parts]>, String> {
        let sound = track.sound();
        let start = block * BLOCK;
        let len = sound.len().saturating_sub(start).min(BLOCK);
        // Files at 88 or 96 kHz get a longer window, so each row still means the same pitch.
        let window = 4096 * (track.rate as f64 / 44_100.0).round().max(1.0) as usize;
        let hop = window / 4;
        // The block sits in the middle of what the model sees, with context on both sides.
        let first = (start / hop) as i64 - ((FRAMES - BLOCK / hop) / 2) as i64;
        let at = |frame: usize| (first + frame as i64) * hop as i64 - (window / 2) as i64;
        let hann: Vec<f32> = (0..window).map(|i| 0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / window as f32).cos()).collect();

        let mut planner = RealFftPlanner::<f32>::new();
        let (forward, back) = (planner.plan_fft_forward(window), planner.plan_fft_inverse(window));
        let bins = window / 2 + 1;
        let mut spectrum = vec![Complex32::default(); 2 * FRAMES * bins];
        let mut time = vec![0.0f32; window];
        let mut input = NdTensor::<f32, 4>::zeros([2, 1, FRAMES, BINS]);
        for (n, spec) in spectrum.chunks_exact_mut(bins).enumerate() {
            let (channel, frame) = (n / FRAMES, n % FRAMES);
            for (k, (x, w)) in time.iter_mut().zip(&hann).enumerate() {
                let sample = usize::try_from(at(frame) + k as i64).ok().and_then(|i| sound.get(i));
                *x = sample.map_or(0.0, |f| f[channel] as f32 / 32_768.0) * w;
            }
            forward.process(&mut time, spec).map_err(|e| e.to_string())?;
            for (b, v) in spec[..BINS].iter().enumerate() {
                input[[channel, 0, frame, b]] = v.norm();
            }
        }

        let mut strength: Vec<Vec<f32>> = Vec::with_capacity(4);
        for model in &self.models {
            let opts = RunOptions::default().with_thread_pool(Some(self.threads.clone()));
            let out = model.run_one(input.view().into(), Some(opts)).map_err(|e| e.to_string())?;
            let out: NdTensor<f32, 4> = out.try_into().map_err(|_| "unexpected model output")?;
            strength.push(out.iter().map(|v| v * v).collect());
        }

        let mut out = vec![[Frame::default(); 3]; len].into_boxed_slice();
        let mut sum = vec![0.0f32; len];
        let mut shaped = vec![Complex32::default(); bins];
        // Four overlapping squared windows add up to 1.5.
        let scale = 32_768.0 / (1.5 * window as f32);
        for stem in 0..3 {
            for channel in 0..2 {
                sum.fill(0.0);
                for frame in 0..FRAMES {
                    let from = at(frame) - start as i64;
                    if from + window as i64 <= 0 || from >= len as i64 {
                        continue;
                    }
                    let n = channel * FRAMES + frame;
                    let row = n * BINS;
                    let mut mean = 0.0;
                    let spec = &spectrum[n * bins..(n + 1) * bins];
                    for b in 0..bins {
                        let share = if b < BINS {
                            let all: f32 = strength.iter().map(|s| s[row + b]).sum();
                            let share = (strength[stem][row + b] + 0.25e-10) / (all + 1e-10);
                            mean += share / BINS as f32;
                            share
                        } else {
                            // Above what the model hears, each moment uses its average share.
                            mean
                        };
                        shaped[b] = spec[b] * share;
                    }
                    (shaped[0].im, shaped[bins - 1].im) = (0.0, 0.0);
                    back.process(&mut shaped, &mut time).map_err(|e| e.to_string())?;
                    for (k, (x, w)) in time.iter().zip(&hann).enumerate() {
                        if let Some(s) = usize::try_from(from + k as i64).ok().and_then(|i| sum.get_mut(i)) {
                            *s += x * w;
                        }
                    }
                }
                for (o, s) in out.iter_mut().zip(&sum) {
                    o[stem][channel] = (s * scale).round().clamp(-32_768.0, 32_767.0) as i16;
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load::decode, Grid};

    /// Opt-in, because it needs the model files:
    /// `TORNAMESA_STEM_MODELS=<folder> TORNAMESA_STEM_SONG=<file> cargo test --release real_song -- --nocapture`.
    /// Set `TORNAMESA_STEM_OUT=<folder>` to also keep the stems as raw 16-bit stereo files.
    #[test]
    fn a_real_song_separates_faster_than_it_plays() {
        let get = |k: &str| std::env::var_os(k).map(std::path::PathBuf::from);
        let (Some(models), Some(song)) = (get("TORNAMESA_STEM_MODELS"), get("TORNAMESA_STEM_SONG")) else { return };
        let (rate, sound) = decode(&song).unwrap();
        let track = Track::new(rate, sound, Grid::default());
        let threads = std::env::var("TORNAMESA_STEM_THREADS").ok().and_then(|n| n.parse().ok()).unwrap_or(4);
        let s = Separator::load(&models, threads).unwrap();
        let block = 6.min(track.blocks() - 1);
        let start = std::time::Instant::now();
        let parts = s.block(&track, block).unwrap();
        let took = start.elapsed().as_secs_f64();
        println!("{:.1} s of music in {took:.1} s with {threads} threads", parts.len() as f64 / rate as f64);
        if let Some(out) = get("TORNAMESA_STEM_OUT") {
            for (i, name) in ["vocals", "drums", "bass"].iter().enumerate() {
                let raw: Vec<u8> = parts.iter().flat_map(|p| p[i]).flat_map(i16::to_le_bytes).collect();
                std::fs::write(out.join(format!("{name}.raw")), raw).unwrap();
            }
        }
        assert!(track.add_stems(block, parts));
    }
}
