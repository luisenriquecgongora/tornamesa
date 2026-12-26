//! Finds the beat grid of a track from its audio, for tracks no DJ program has a grid for.
//!
//! 1. The Beat This! model (CPJKU, MIT; `models/beat-this`) marks beats and bar starts, 50 frames a
//!    second. It is good at tempo but 3 to 15 ms late, too coarse for sync.
//! 2. [`fit`] finds the one steady tempo that explains those beats. Tracks without one are
//!    refused: a wrong grid is worse for a DJ than none.
//! 3. [`attack_shift`] moves the grid onto the sharp start of the sound at the beats.
//!
//! Times are in the timeline of [`crate::waveform::analyse`], so grid and waveform agree.

use realfft::RealFftPlanner;
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// The sample rate the model listens at.
pub const RATE: u32 = 22_050;
const FFT: usize = 1024;
const HOP: usize = 441;
const MELS: usize = 128;
const FRAMES_PER_SECOND: f64 = 50.0;
/// Frames per model run (30 s), and the frames at each end whose answers are thrown away.
const CHUNK: usize = 1500;
const BORDER: usize = 6;
/// How far a beat may be from the grid and still count as on it.
const ON_GRID_S: f64 = 0.03;
/// Share of the beats that must be on the grid before we trust it.
const MIN_ON_GRID: f64 = 0.5;
/// Share that makes a few parts of the track enough.
const CLEAR: f64 = 0.8;
/// Tempo range a grid is written in; outside it the tempo is halved or doubled.
const BPM_RANGE: (f64, f64) = (70.0, 180.0);
/// The model's typical lateness, used when the track has no clear attack to measure.
const MODEL_LATE_S: f64 = 0.008;

/// A steady beat grid.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub bpm: f64,
    /// A bar start near the beginning of the track, in seconds.
    pub first_bar_s: f64,
    /// Share of the beats heard that are on the grid, 0 to 1.
    pub on_grid: f64,
}

impl Grid {
    /// The same grid at half or double tempo when that is what the track's own tag says: 75 and
    /// 150 BPM fit the same beats, and the tag is how the DJ already knows the track.
    pub fn like_tag(self, tag: Option<f64>) -> Grid {
        let close = |bpm: f64| tag.is_some_and(|t| (t / bpm - 1.0).abs() < 0.02);
        let bpm = [self.bpm / 2.0, self.bpm * 2.0].into_iter().find(|b| close(*b)).unwrap_or(self.bpm);
        Grid { bpm, ..self }
    }
}

/// Raise when a change to this file gives different grids, so saved ones are worked out again.
const VERSION: u32 = 1;

/// One line of the saved results.
#[derive(Serialize, Deserialize)]
struct Line {
    v: u32,
    path: String,
    size: u64,
    modified: u64,
    /// `None`: listened to, no steady beat.
    grid: Option<Grid>,
}

/// Results already worked out, kept on the music drive in `.tornamesa/beats.jsonl`. Every track is
/// saved as soon as it is done, so a stopped run continues where it was.
pub struct Saved {
    file: PathBuf,
    known: HashMap<String, Line>,
    out: Mutex<Option<std::fs::File>>,
}

impl Saved {
    pub fn open(drive: &Path) -> Saved {
        let file = drive.join(".tornamesa").join("beats.jsonl");
        // Unreadable lines (a run cut off while writing) are simply worked out again.
        let known = std::fs::read(&file)
            .map(|b| String::from_utf8_lossy(&b).lines().filter_map(|l| serde_json::from_str::<Line>(l).ok()).map(|l| (l.path.clone(), l)).collect())
            .unwrap_or_default();
        Saved { file, known, out: Mutex::new(None) }
    }

    /// The saved answer for a file, if it has not changed since.
    pub fn get(&self, path: &str, stamp: (u64, u64)) -> Option<Option<Grid>> {
        self.known.get(path).filter(|l| l.v == VERSION && (l.size, l.modified) == stamp).map(|l| l.grid)
    }

    pub fn put(&self, path: &str, (size, modified): (u64, u64), grid: Option<Grid>) -> std::io::Result<()> {
        let line = serde_json::to_string(&Line { v: VERSION, path: path.into(), size, modified, grid })?;
        let mut out = self.out.lock().expect("lock");
        if out.is_none() {
            std::fs::create_dir_all(self.file.parent().expect("has a folder"))?;
            *out = Some(std::fs::OpenOptions::new().create(true).append(true).open(&self.file)?);
        }
        // The line break comes first, so a line cut off earlier cannot spoil this one.
        out.as_mut().expect("opened above").write_all(format!("\n{line}").as_bytes())
    }
}

/// Size and time of last change: how we notice that a file is a different one now.
pub fn stamp(path: &Path) -> (u64, u64) {
    let Ok(m) = std::fs::metadata(path) else { return (0, 0) };
    let modified = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    (m.len(), modified.map_or(0, |d| d.as_secs()))
}

/// Brings a mono stream to [`RATE`] with a windowed-sinc filter, while it is being decoded.
pub struct Resampler {
    up: usize,
    down: usize,
    /// One filter per output phase.
    filters: Vec<Vec<f32>>,
    buf: Vec<f32>,
    /// Position of the next output sample, in 1/up input samples from the start of `buf`.
    next: usize,
    pub out: Vec<f32>,
}

impl Resampler {
    pub fn new(rate: u32) -> Self {
        let gcd = |mut a: usize, mut b: usize| {
            while b > 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let g = gcd(rate.max(1) as usize, RATE as usize);
        let (up, down) = (RATE as usize / g, rate.max(1) as usize / g);
        // Cut a little below the lower half rate; 16 zero crossings each side.
        let cut = 0.95 * (up as f64 / down as f64).min(1.0);
        let half = (16.0 / cut).ceil() as usize;
        let filters = (0..up)
            .map(|p| {
                let mut f: Vec<f64> = (0..2 * half)
                    .map(|i| {
                        let x = i as f64 - (half as f64 - 1.0) - p as f64 / up as f64;
                        let sinc = if x == 0.0 { 1.0 } else { (PI * cut * x).sin() / (PI * cut * x) };
                        let w = (PI * x / (2.0 * half as f64)).cos().powi(2);
                        sinc * w
                    })
                    .collect();
                let sum: f64 = f.iter().sum();
                f.iter_mut().for_each(|v| *v /= sum);
                f.into_iter().map(|v| v as f32).collect()
            })
            .collect();
        // Leading silence, so the first output sample is centred on the first input sample.
        Resampler { up, down, filters, buf: vec![0.0; half - 1], next: 0, out: Vec::new() }
    }

    pub fn push(&mut self, x: f32) {
        self.buf.push(x);
        if self.buf.len() >= 8192 {
            self.drain();
        }
    }

    fn drain(&mut self) {
        let len = self.filters[0].len();
        while self.next / self.up + len <= self.buf.len() {
            let (at, phase) = (self.next / self.up, self.next % self.up);
            let v = self.buf[at..at + len].iter().zip(&self.filters[phase]).map(|(a, b)| a * b).sum();
            self.out.push(v);
            self.next += self.down;
        }
        let used = (self.next / self.up).min(self.buf.len());
        self.buf.drain(..used);
        self.next -= used * self.up;
    }

    pub fn finish(mut self) -> Vec<f32> {
        let tail = self.filters[0].len() / 2;
        self.buf.extend(std::iter::repeat_n(0.0, tail));
        self.drain();
        self.out
    }
}

/// Triangular mel filters on the Slaney scale, 30 Hz to 11 kHz, as (first bin, weights).
fn mel_filters() -> Vec<(usize, Vec<f32>)> {
    const STEP: f64 = 200.0 / 3.0;
    let log_step = 6.4f64.ln() / 27.0;
    let to_mel = |hz: f64| if hz < 1000.0 { hz / STEP } else { 15.0 + (hz / 1000.0).ln() / log_step };
    let to_hz = |m: f64| if m < 15.0 { m * STEP } else { 1000.0 * ((m - 15.0) * log_step).exp() };
    let (lo, hi) = (to_mel(30.0), to_mel(11_000.0));
    let edge: Vec<f64> = (0..MELS + 2).map(|i| to_hz(lo + (hi - lo) * i as f64 / (MELS + 1) as f64)).collect();
    (0..MELS)
        .map(|m| {
            let w: Vec<f32> = (0..=FFT / 2)
                .map(|k| {
                    let hz = k as f64 * RATE as f64 / FFT as f64;
                    let up = (hz - edge[m]) / (edge[m + 1] - edge[m]);
                    let down = (edge[m + 2] - hz) / (edge[m + 2] - edge[m + 1]);
                    up.min(down).max(0.0) as f32
                })
                .collect();
            let first = w.iter().position(|v| *v > 0.0).unwrap_or(0);
            let last = w.iter().rposition(|v| *v > 0.0).map_or(first, |l| l + 1);
            (first, w[first..last].to_vec())
        })
        .collect()
}

/// The log-mel spectrogram the model was trained on (torchaudio's, frame-length normalised).
fn spectrogram(x: &[f32]) -> Vec<[f32; MELS]> {
    if x.len() <= FFT {
        return Vec::new();
    }
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT);
    let window: Vec<f32> = (0..FFT).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / FFT as f64).cos()) as f32).collect();
    let filters = mel_filters();
    let (mut frame, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
    let last = x.len() as isize - 1;
    (0..=x.len() / HOP)
        .map(|n| {
            let start = (n * HOP) as isize - (FFT / 2) as isize;
            for (i, v) in frame.iter_mut().enumerate() {
                // Mirror the signal at both ends.
                let mut at = (start + i as isize).abs();
                if at > last {
                    at = 2 * last - at;
                }
                *v = x[at as usize] * window[i];
            }
            fft.process(&mut frame, &mut spec).expect("buffer sizes match");
            let mut row = [0.0; MELS];
            for (out, (first, w)) in row.iter_mut().zip(&filters) {
                let sum: f32 = w.iter().zip(&spec[*first..]).map(|(w, c)| w * c.norm()).sum();
                *out = (1000.0 * sum / (FFT as f32).sqrt()).ln_1p();
            }
            row
        })
        .collect()
}

/// One run at a time: the model already uses every core, and each run needs a lot of memory.
fn model() -> Result<&'static Mutex<Model>, String> {
    static MODEL: OnceLock<Result<Mutex<Model>, String>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            Model::load_static_slice(include_bytes!("../models/beat-this/small0.onnx"))
                .map(Mutex::new)
                .map_err(|e| format!("cannot load the beat model: {e}"))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

/// A frame nobody has listened to yet.
const UNHEARD: f32 = -1000.0;

/// The model's beat and bar-start scores per frame: above 0 means "more likely than not".
struct Heard {
    beat: Vec<f32>,
    bar: Vec<f32>,
}

/// Where each 30-second part of a track starts, in frames.
fn parts(frames: usize) -> Vec<usize> {
    let keep = CHUNK - 2 * BORDER;
    // The last part moves back to end with the track, so it is not mostly silence.
    (0..frames).step_by(keep).map(|from| from.min(frames.saturating_sub(keep))).collect()
}

/// Listens to some [`parts`] and fills in their scores. Where parts overlap the first one counts,
/// as in the original code.
fn listen(spec: &[[f32; MELS]], starts: &[usize], heard: &mut Heard, stop: &AtomicBool) -> Result<(), String> {
    let model = model()?;
    let keep = CHUNK - 2 * BORDER;
    for &start in starts {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        let mut input = NdTensor::<f32, 3>::zeros([1, CHUNK, MELS]);
        for i in 0..CHUNK {
            let Some(row) = (start + i).checked_sub(BORDER).and_then(|at| spec.get(at)) else { continue };
            for (m, v) in row.iter().enumerate() {
                input[[0, i, m]] = *v;
            }
        }
        let [b, d] = {
            let model = model.lock().map_err(|_| "the beat model stopped working")?;
            let id = |name: &str| model.node_id(name).map_err(|e| e.to_string());
            let ids = [id("beat")?, id("downbeat")?];
            model.run_n(vec![(id("spect")?, input.view().into())], ids, None).map_err(|e| format!("beat model: {e}"))?
        };
        for (value, out) in [(b, &mut heard.beat), (d, &mut heard.bar)] {
            let t: NdTensor<f32, 2> = value.try_into().map_err(|_| "unexpected beat model output")?;
            for i in 0..keep.min(spec.len() - start) {
                if out[start + i] == UNHEARD {
                    out[start + i] = t[[0, i + BORDER]];
                }
            }
        }
    }
    Ok(())
}

/// Beat times in seconds: the highest frame within 70 ms, refined between frames.
fn peaks(score: &[f32]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for (k, &v) in score.iter().enumerate() {
        let around = &score[k.saturating_sub(3)..(k + 4).min(score.len())];
        if v <= 0.0 || around.iter().any(|o| *o > v) {
            continue;
        }
        let mut at = k as f64;
        if k > 0 && k + 1 < score.len() {
            let (a, b, c) = (score[k - 1] as f64, v as f64, score[k + 1] as f64);
            let bend = a - 2.0 * b + c;
            if bend < 0.0 {
                at += (0.5 * (a - c) / bend).clamp(-0.5, 0.5);
            }
        }
        let t = at / FRAMES_PER_SECOND;
        if out.last().is_none_or(|l| t - l > 0.1) {
            out.push(t);
        }
    }
    out
}

/// Distance from a time to the nearest beat of a grid.
fn off_grid(t: f64, period: f64, phase: f64) -> f64 {
    t - phase - ((t - phase) / period).round() * period
}

fn share_on(beats: &[f64], period: f64, phase: f64) -> f64 {
    beats.iter().filter(|t| off_grid(**t, period, phase).abs() < ON_GRID_S).count() as f64 / beats.len() as f64
}

/// Best phase for a known period: the median distance of the beats already near the grid.
fn settle(beats: &[f64], period: f64, phase: f64) -> f64 {
    let mut r: Vec<f64> = beats.iter().map(|t| off_grid(*t, period, phase)).filter(|r| r.abs() < ON_GRID_S).collect();
    r.sort_by(f64::total_cmp);
    phase + r.get(r.len() / 2).copied().unwrap_or(0.0)
}

/// The steady tempo behind the beats: (seconds per beat, a beat's time, share of beats on it).
fn fit(beats: &[f64]) -> Option<(f64, f64, f64)> {
    if beats.len() < 16 {
        return None;
    }
    let mut gaps: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let about = 60.0 / gaps[gaps.len() / 2];
    // Try every tempo within 4%: at the right one, all beats point the same way round the circle.
    let (mut best, mut period, mut phase) = (0.0, 0.0, 0.0);
    for i in 0..=(about * 0.08 / 0.005) as usize {
        let p = 60.0 / (about * 0.96 + i as f64 * 0.005);
        let (s, c) = beats.iter().fold((0.0, 0.0), |(s, c), t| {
            let (a, b) = (2.0 * PI * t / p).sin_cos();
            (s + a, c + b)
        });
        if s * s + c * c > best {
            (best, period, phase) = (s * s + c * c, p, s.atan2(c) / (2.0 * PI) * p);
        }
    }
    // Then a straight line through the beats near that grid, twice more strictly.
    for near in [0.05, 0.03, 0.02, 0.02] {
        let on: Vec<(f64, f64)> = beats
            .iter()
            .filter(|t| off_grid(**t, period, phase).abs() < near)
            .map(|t| (((t - phase) / period).round(), *t))
            .collect();
        if on.len() < 8 {
            return None;
        }
        let n = on.len() as f64;
        let (mk, mt) = (on.iter().map(|v| v.0).sum::<f64>() / n, on.iter().map(|v| v.1).sum::<f64>() / n);
        let var: f64 = on.iter().map(|v| (v.0 - mk).powi(2)).sum();
        if var == 0.0 {
            return None;
        }
        period = on.iter().map(|v| (v.0 - mk) * (v.1 - mt)).sum::<f64>() / var;
        phase = mt - period * mk;
    }
    let mut on = share_on(beats, period, phase);
    // Most music is made at a whole tempo. Take it when the beats agree just as well.
    let whole = (60.0 / period).round();
    if (60.0 / period - whole).abs() < 0.04 {
        let p = 60.0 / whole;
        let mid = phase + ((beats[beats.len() / 2] - phase) / period).round() * period;
        let ph = settle(beats, p, mid);
        let share = share_on(beats, p, ph);
        if share >= on - 0.02 {
            (period, phase, on) = (p, ph, share);
        }
    }
    Some((period, phase, on))
}

/// How far the sound really starts from the grid's beats, in seconds; `None` when no start stands out.
fn attack_shift(x: &[f32], period: f64, phase: f64) -> Option<f64> {
    const WINDOW: usize = 128;
    const REACH_MS: i32 = 40;
    /// Compare with the sound 4 ms earlier.
    const LAG: usize = 4;
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
    let window: Vec<f32> = (0..WINDOW).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / WINDOW as f64).cos()) as f32).collect();
    let (mut frame, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
    let steps = (2 * REACH_MS + 1) as usize;
    let mut rise = vec![0.0f64; steps];
    let seconds = x.len() as f64 / RATE as f64;
    let mut t = phase.rem_euclid(period);
    let mut mags = vec![[0.0f32; WINDOW / 2 + 1]; steps + LAG];
    while t < seconds {
        let start = |i: usize| ((t + (i as f64 - (REACH_MS as f64) - LAG as f64) / 1000.0) * RATE as f64).round() as isize - (WINDOW / 2) as isize;
        if start(0) >= 0 && start(steps + LAG - 1) as usize + WINDOW <= x.len() {
            for (i, m) in mags.iter_mut().enumerate() {
                let at = start(i) as usize;
                for (f, (a, w)) in frame.iter_mut().zip(x[at..at + WINDOW].iter().zip(&window)) {
                    *f = a * w;
                }
                fft.process(&mut frame, &mut spec).expect("buffer sizes match");
                for (o, c) in m.iter_mut().zip(&spec) {
                    *o = (100.0 * c.norm()).ln_1p();
                }
            }
            for i in 0..steps {
                rise[i] += mags[i + LAG].iter().zip(&mags[i]).map(|(a, b)| (a - b).max(0.0) as f64).sum::<f64>();
            }
        }
        t += period;
    }
    let (at, top) = rise.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut sorted = rise.clone();
    sorted.sort_by(f64::total_cmp);
    let usual = sorted[steps / 2];
    // Not a peak at the very edge, and clearly above the usual level.
    (at > 0 && at + 1 < steps && top > 1.5 * usual).then(|| (at as f64 - REACH_MS as f64) / 1000.0)
}

/// The beat grid of a track, from mono sound at [`RATE`]. `Ok(None)` when it has no steady beat.
/// Setting `stop` ends it with an error within a few seconds.
pub fn find(x: &[f32], stop: &AtomicBool) -> Result<Option<Grid>, String> {
    let spec = spectrogram(x);
    if spec.is_empty() {
        return Ok(None);
    }
    // Listening is the slow part. Three parts of the track are enough when they clearly agree on
    // one tempo; otherwise listen to the rest too.
    let all = parts(spec.len());
    let few: Vec<usize> = if all.len() > 4 { [1, all.len() / 2, all.len() - 2].map(|i| all[i]).into() } else { all.clone() };
    let mut heard = Heard { beat: vec![UNHEARD; spec.len()], bar: vec![UNHEARD; spec.len()] };
    listen(&spec, &few, &mut heard, stop)?;
    let mut found = fit(&peaks(&heard.beat));
    if few.len() < all.len() && found.is_none_or(|f| f.2 < CLEAR) {
        let rest: Vec<usize> = all.into_iter().filter(|s| !few.contains(s)).collect();
        listen(&spec, &rest, &mut heard, stop)?;
        found = fit(&peaks(&heard.beat));
    }
    let Some((mut period, mut phase, on_grid)) = found else { return Ok(None) };
    if on_grid < MIN_ON_GRID {
        return Ok(None);
    }
    while 60.0 / period < BPM_RANGE.0 {
        period /= 2.0;
    }
    while 60.0 / period > BPM_RANGE.1 {
        period *= 2.0;
    }
    // The bar starts on the beat of four with the best bar-start scores.
    phase = phase.rem_euclid(period);
    let mut score = [(0.0f64, 0u32); 4];
    for i in 0.. {
        let at = ((phase + i as f64 * period) * FRAMES_PER_SECOND).round() as usize;
        let Some(v) = heard.bar.get(at) else { break };
        if *v == UNHEARD {
            continue;
        }
        score[i % 4].0 += *v as f64;
        score[i % 4].1 += 1;
    }
    let mean = |i: usize| score[i].0 / score[i].1.max(1) as f64;
    let first = (0..4).max_by(|a, b| mean(*a).total_cmp(&mean(*b))).unwrap_or(0);
    let shift = attack_shift(x, period, phase).unwrap_or(-MODEL_LATE_S);
    let first_bar_s = (phase + first as f64 * period + shift).rem_euclid(4.0 * period);
    Ok(Some(Grid { bpm: 60.0 / period, first_bar_s, on_grid }))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    static GO: AtomicBool = AtomicBool::new(false);

    /// Kick on every beat, snare on 2 and 4, hats between; returns the sound at `rate`.
    pub fn song(rate: u32, seconds: f64, bpm: f64, first: f64) -> Vec<f32> {
        let n = (rate as f64 * seconds) as usize;
        let mut x = vec![0.0f32; n];
        let mut seed = 1u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f64 / 8_388_608.0 - 1.0
        };
        let period = 60.0 / bpm;
        let mut i = 0;
        while first + i as f64 * period < seconds {
            let beat = first + i as f64 * period;
            let mut hit = |at: f64, len: f64, f: &mut dyn FnMut(f64) -> f64| {
                let from = (at * rate as f64).ceil() as usize;
                for (k, v) in x.iter_mut().enumerate().skip(from).take((len * rate as f64) as usize) {
                    *v += (0.4 * f(k as f64 / rate as f64 - at)) as f32;
                }
            };
            let loud = if i % 4 == 0 { 1.2 } else { 1.0 };
            hit(beat, 0.25, &mut |t| loud * (2.0 * PI * (50.0 * t + 1.8 * (1.0 - (-t / 0.03).exp()))).sin() * (-t / 0.08).exp());
            hit(beat + period / 2.0, 0.05, &mut |t| 0.25 * noise() * (-t / 0.01).exp());
            if i % 2 == 1 {
                hit(beat, 0.05, &mut |t| 0.5 * noise() * (-t / 0.01).exp());
            }
            i += 1;
        }
        x
    }

    fn resample(x: &[f32], rate: u32) -> Vec<f32> {
        let mut r = Resampler::new(rate);
        x.iter().for_each(|v| r.push(*v));
        r.finish()
    }

    #[test]
    fn resampling_keeps_time_and_level() {
        for rate in [44_100, 48_000, 96_000, 22_050] {
            let x: Vec<f32> = (0..rate * 2).map(|i| (2.0 * PI * 440.0 * i as f64 / rate as f64).sin() as f32).collect();
            let y = resample(&x, rate);
            assert!((y.len() as i64 - 2 * RATE as i64).abs() <= 1, "{rate}: {}", y.len());
            for (i, v) in y.iter().enumerate().take(2 * RATE as usize - 100).skip(100) {
                let want = (2.0 * PI * 440.0 * i as f64 / RATE as f64).sin() as f32;
                assert!((v - want).abs() < 0.002, "{rate} Hz, sample {i}: {v} vs {want}");
            }
        }
    }

    #[test]
    fn finds_tempo_and_places_beats_on_the_attack() {
        for (rate, seconds, bpm, first) in [(44_100, 40.0, 128.0, 0.4173), (48_000, 25.0, 100.0, 0.31)] {
            let g = find(&resample(&song(rate, seconds, bpm, first), rate), &GO).unwrap().expect("a grid");
            let off = off_grid(g.first_bar_s, 60.0 / bpm, first) * 1000.0;
            eprintln!("{bpm}: {g:?}, {off:+.1} ms from the true beat");
            assert!((g.bpm - bpm).abs() < 0.03, "{g:?}");
            assert!(off.abs() < 3.0, "{bpm}: {off} ms");
        }
    }

    #[test]
    fn refuses_music_without_a_steady_beat() {
        assert_eq!(find(&vec![0.0; RATE as usize * 40], &GO).unwrap(), None);
        assert_eq!(find(&[], &GO).unwrap(), None);
        // Beats at uneven distances fit no single tempo.
        let uneven: Vec<f64> = (0..200).map(|i| i as f64 * 0.5 + 0.2 * (i as f64 * 1.7).sin()).collect();
        assert!(fit(&uneven).is_none_or(|f| f.2 < MIN_ON_GRID), "{:?}", fit(&uneven));
    }

    #[test]
    fn stops_when_asked() {
        assert!(find(&vec![0.0; RATE as usize * 40], &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn follows_the_tag_between_half_and_double_tempo() {
        let g = Grid { bpm: 150.0, first_bar_s: 0.5, on_grid: 0.9 };
        assert_eq!(g.like_tag(Some(75.0)).bpm, 75.0);
        assert_eq!(g.like_tag(Some(149.0)).bpm, 150.0);
        assert_eq!(g.like_tag(Some(100.0)).bpm, 150.0);
        assert_eq!(g.like_tag(None).bpm, 150.0);
    }

    #[test]
    fn saved_results_survive_a_cut_off_run_and_notice_changed_files() {
        let drive = std::env::temp_dir().join(format!("tornamesa-beats-{}", std::process::id()));
        std::fs::create_dir_all(&drive).unwrap();
        let g = Grid { bpm: 128.0, first_bar_s: 0.25, on_grid: 1.0 };
        let s = Saved::open(&drive);
        assert!(!drive.join(".tornamesa").exists(), "only looking writes nothing");
        s.put("a.mp3", (10, 1), Some(g)).unwrap();
        s.put("b.mp3", (20, 2), None).unwrap();
        drop(s);
        let file = drive.join(".tornamesa/beats.jsonl");
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.extend(b"\n{\"v\":1,\"path\":\"c.m");
        std::fs::write(&file, bytes).unwrap();
        Saved::open(&drive).put("d.mp3", (40, 4), Some(g)).unwrap();
        let s = Saved::open(&drive);
        assert_eq!(s.get("a.mp3", (10, 1)), Some(Some(g)));
        assert_eq!(s.get("b.mp3", (20, 2)), Some(None));
        assert_eq!(s.get("d.mp3", (40, 4)), Some(Some(g)));
        assert_eq!(s.get("a.mp3", (11, 1)), None, "the file changed");
        assert_eq!(s.get("c.mp3", (30, 3)), None);
        std::fs::remove_dir_all(&drive).unwrap();
    }

    /// Compares with the original Python model on the same sound: `TORNAMESA_BEATS_ORACLE=<folder>`
    /// holds `sound.f32` (mono, 22050 Hz), `spec.f32` and `beat.f32` made by the original code.
    #[test]
    fn matches_the_original_model() {
        let Ok(folder) = std::env::var("TORNAMESA_BEATS_ORACLE") else { return };
        let read = |n: &str| -> Vec<f32> {
            let b = std::fs::read(Path::new(&folder).join(n)).unwrap();
            b.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
        };
        let apart = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        let spec = spectrogram(&read("sound.f32"));
        let flat: Vec<f32> = spec.iter().flatten().copied().collect();
        let (theirs, beat) = (read("spec.f32"), read("beat.f32"));
        assert_eq!((flat.len(), spec.len()), (theirs.len(), beat.len()));
        let started = std::time::Instant::now();
        let mut heard = Heard { beat: vec![UNHEARD; spec.len()], bar: vec![UNHEARD; spec.len()] };
        listen(&spec, &parts(spec.len()), &mut heard, &GO).unwrap();
        let ours = heard.beat;
        eprintln!("spectrogram apart {}, beats apart {}, {:.1} s", apart(&flat, &theirs), apart(&ours, &beat), started.elapsed().as_secs_f64());
        assert!(apart(&flat, &theirs) < 0.01 && apart(&ours, &beat) < 0.1);
    }

    /// Compares with the Serato grids of real music (read-only):
    /// `TORNAMESA_BEATS_CHECK=<folder> cargo test --release real_music -- --nocapture`.
    /// `TORNAMESA_BEATS_COUNT` sets how many tracks, spread over the folder (default 10).
    #[test]
    fn real_music_matches_serato() {
        let Ok(folder) = std::env::var("TORNAMESA_BEATS_CHECK") else { return };
        let count: usize = std::env::var("TORNAMESA_BEATS_COUNT").ok().and_then(|n| n.parse().ok()).unwrap_or(10);
        let files: Vec<_> = crate::tracks::list_files(Path::new(&folder))
            .into_iter()
            .filter(|p| crate::audio::check(p).playable && !crate::serato::read_file_tags(p).grid.is_empty())
            .collect();
        for p in files.iter().step_by((files.len() / count).max(1)).take(count) {
            let started = std::time::Instant::now();
            let Ok((a, sound)) = crate::waveform::analyse_with_sound(p, true) else { continue };
            let decoded = started.elapsed().as_secs_f64();
            let tags = crate::serato::read_file_tags(p);
            let serato = crate::anlz::beats_from_serato(&tags.grid, a.duration_ms);
            let found = find(&sound, &GO).unwrap().map(|g| g.like_tag(tags.bpm));
            let took = started.elapsed().as_secs_f64();
            let name: String = p.file_name().unwrap().to_string_lossy().chars().take(28).collect();
            let Some(g) = found else {
                eprintln!("{name:28} no steady beat; Serato {:.2}; {took:.1} s", serato[0].bpm);
                continue;
            };
            let ours = crate::anlz::beats_from_analysis(&g, a.duration_ms);
            // Serato's nearest beat, a tenth of the way in and a tenth from the end.
            let gap = |b: &crate::anlz::Beat| {
                let s = serato.iter().min_by_key(|s| s.time_ms.abs_diff(b.time_ms)).unwrap();
                (b.time_ms as i64 - s.time_ms as i64, s.number == b.number)
            };
            let (start, end) = (gap(&ours[ours.len() / 10]), gap(&ours[ours.len() * 9 / 10]));
            eprintln!(
                "{name:28} {:7.2} vs {:7.2} | on grid {:.2} | from Serato {:+} .. {:+} ms, same bar {} | {decoded:.1} + {:.1} s for {} s",
                g.bpm, serato[0].bpm, g.on_grid, start.0, end.0, start.1, took - decoded, a.duration_ms / 1000
            );
        }
    }

    #[test]
    fn a_tempo_near_a_whole_number_is_not_rounded_when_it_would_drift() {
        let beats = |bpm: f64| (0..600).map(|i| 0.3 + i as f64 * 60.0 / bpm).collect::<Vec<_>>();
        assert!((60.0 / fit(&beats(128.0)).unwrap().0 - 128.0).abs() < 1e-9);
        assert!((60.0 / fit(&beats(127.97)).unwrap().0 - 127.97).abs() < 0.002);
    }
}
