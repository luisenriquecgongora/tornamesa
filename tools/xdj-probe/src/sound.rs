//! What to play: beeps to find the channels, then two songs. Fills any number of output channels.
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;
use symphonia::core::{audio::SampleBuffer, errors::Error, formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint};

/// Quiet on purpose: the console may be connected to loud speakers.
const BEEP: f32 = 0.05;
const SONG: f32 = 0.25;
const MAX_SECONDS: usize = 60;

pub enum Source {
    /// Beeps on one channel pair; higher pairs beep higher.
    Beep { pair: usize },
    /// One stereo song per channel pair.
    Songs(Vec<Vec<[f32; 2]>>),
}

pub struct Player {
    source: Source,
    rate: u32,
    frame: usize,
    last: Option<Instant>,
}

/// Counters the audio callback updates without locking.
pub static CALLBACKS: AtomicUsize = AtomicUsize::new(0);
pub static LATE: AtomicUsize = AtomicUsize::new(0);
pub static WORST_US: AtomicU64 = AtomicU64::new(0);

pub fn reset_counters() {
    CALLBACKS.store(0, Ordering::Relaxed);
    LATE.store(0, Ordering::Relaxed);
    WORST_US.store(0, Ordering::Relaxed);
}

impl Player {
    pub fn new(source: Source, rate: u32) -> Self {
        Player { source, rate, frame: 0, last: None }
    }

    /// Notes when a callback came more than two buffers after the previous one: an audible gap.
    pub fn tick(&mut self, frames: usize) {
        let now = Instant::now();
        if let Some(last) = self.last {
            let us = (now - last).as_micros() as u64;
            WORST_US.fetch_max(us, Ordering::Relaxed);
            if us > 2_000_000 * frames as u64 / self.rate as u64 {
                LATE.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.last = Some(now);
        CALLBACKS.fetch_add(1, Ordering::Relaxed);
    }

    pub fn sample(&self, offset: usize, channel: usize) -> f32 {
        let f = self.frame + offset;
        match &self.source {
            Source::Beep { pair } => {
                let t = f as f32 / self.rate as f32;
                if channel / 2 != *pair || t % 0.5 > 0.2 {
                    return 0.0;
                }
                let hz = 330.0 * (1.0 + *pair as f32 * 0.5);
                (t * hz * std::f32::consts::TAU).sin() * BEEP
            }
            Source::Songs(songs) => songs.get(channel / 2).and_then(|s| s.get(f)).map_or(0.0, |s| s[channel % 2] * SONG),
        }
    }

    pub fn advance(&mut self, frames: usize) {
        self.frame += frames;
    }
}

/// The first minute of a song as stereo at `rate`. The file is only read.
pub fn load(path: &Path, rate: u32) -> Result<Vec<[f32; 2]>, String> {
    let err = |e: Error| format!("{}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(err)?
        .format;
    let track = format.default_track().ok_or("no audio track")?;
    let (id, from) = (track.id, track.codec_params.sample_rate.ok_or("unknown sample rate")?);
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &Default::default()).map_err(err)?;
    let mut out: Vec<[f32; 2]> = Vec::new();
    while out.len() < from as usize * MAX_SECONDS {
        let Ok(packet) = format.next_packet() else { break };
        if packet.track_id() != id {
            continue;
        }
        let Ok(audio) = decoder.decode(&packet) else { continue };
        let spec = *audio.spec();
        let mut buf = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
        buf.copy_interleaved_ref(audio);
        let n = spec.channels.count().max(1);
        out.extend(buf.samples().chunks_exact(n).map(|c| [c[0], c[if n > 1 { 1 } else { 0 }]]));
    }
    if out.is_empty() {
        return Err(format!("{}: no audio decoded", path.display()));
    }
    Ok(resample(&out, from, rate))
}

/// Straight-line resampling: good enough to hear which channel a song is on.
fn resample(x: &[[f32; 2]], from: u32, to: u32) -> Vec<[f32; 2]> {
    if from == to {
        return x.to_vec();
    }
    let n = (x.len() as u64 * to as u64 / from as u64) as usize;
    (0..n)
        .map(|i| {
            let p = i as f64 * from as f64 / to as f64;
            let (a, t) = (p as usize, p.fract() as f32);
            let (l, r) = (x[a.min(x.len() - 1)], x[(a + 1).min(x.len() - 1)]);
            [l[0] + (r[0] - l[0]) * t, l[1] + (r[1] - l[1]) * t]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beep_stays_on_its_pair_and_quiet() {
        let p = Player::new(Source::Beep { pair: 1 }, 48_000);
        let peak = |c: usize| (0..48_000).map(|i| p.sample(i, c).abs()).fold(0.0, f32::max);
        assert_eq!((peak(0), peak(1), peak(4)), (0.0, 0.0, 0.0));
        assert!(peak(2) > 0.04 && peak(3) <= BEEP);
    }

    #[test]
    fn each_song_has_its_own_pair_and_ends_in_silence() {
        let mut p = Player::new(Source::Songs(vec![vec![[1.0, 0.0]; 2], vec![[0.0, 1.0]; 2]]), 48_000);
        assert_eq!([0, 1, 2, 3, 4].map(|c| p.sample(0, c)), [SONG, 0.0, 0.0, SONG, 0.0]);
        p.advance(2);
        assert_eq!(p.sample(0, 0), 0.0);
    }

    #[test]
    fn resampling_keeps_the_length_in_seconds() {
        assert_eq!(resample(&vec![[0.5, 0.5]; 44_100], 44_100, 48_000).len(), 48_000);
    }
}
