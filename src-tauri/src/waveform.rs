//! Waveforms for the player: decode a track (symphonia, MPL-2.0), measure it 150 times a second
//! (peak, loudness, and low / mid / high band energy), and encode the measurements the way Pioneer
//! players expect them (see anlz.rs and docs/RESEARCH.md).
//!
//! The encodings' scaling is fitted to rekordbox's own waveforms of real tracks by the opt-in
//! calibration test at the bottom of this file.

use crate::anlz::Waveforms;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Players draw detailed waveforms at 150 segments per second (half a CD frame).
pub const SEGMENTS_PER_SECOND: u32 = 150;

/// One 1/150-second slice of the track, amplitudes in 0..=1 (full scale).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Segment {
    pub peak: f32,
    pub rms: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Analysis {
    pub duration_ms: u32,
    pub segments: Vec<Segment>,
    pub sample_rate: u32,
    /// Bits per sample of the source, when the format has one (not MP3/AAC).
    pub bits: Option<u32>,
}

/// RBJ biquad filter.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn new(kind: char, freq: f32, rate: f32) -> Self {
        let w = 2.0 * std::f32::consts::PI * freq / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let (b0, b1, b2) = if kind == 'l' {
            ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0)
        } else {
            ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0)
        };
        let a0 = 1.0 + alpha;
        Biquad { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: -2.0 * cos / a0, a2: (1.0 - alpha) / a0, z1: 0.0, z2: 0.0 }
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Band edges: lows below 200 Hz, highs above 2.5 kHz, mids between.
const LOW_HZ: f32 = 200.0;
const HIGH_HZ: f32 = 2500.0;

/// Turns a mono sample stream into 1/150-second segments.
pub struct Meter {
    rate: u32,
    low: Biquad,
    mid_hp: Biquad,
    mid_lp: Biquad,
    high: Biquad,
    n: u64,
    acc: [f64; 4],
    peak: f32,
    count: u32,
    pub segments: Vec<Segment>,
}

impl Meter {
    pub fn new(rate: u32) -> Self {
        let r = rate as f32;
        Meter {
            rate,
            low: Biquad::new('l', LOW_HZ, r),
            mid_hp: Biquad::new('h', LOW_HZ, r),
            mid_lp: Biquad::new('l', HIGH_HZ, r),
            high: Biquad::new('h', HIGH_HZ, r),
            n: 0,
            acc: [0.0; 4],
            peak: 0.0,
            count: 0,
            segments: Vec::new(),
        }
    }

    pub fn push(&mut self, x: f32) {
        let low = self.low.run(x);
        let mid = self.mid_lp.run(self.mid_hp.run(x));
        let high = self.high.run(x);
        self.acc[0] += (x * x) as f64;
        self.acc[1] += (low * low) as f64;
        self.acc[2] += (mid * mid) as f64;
        self.acc[3] += (high * high) as f64;
        self.peak = self.peak.max(x.abs());
        self.count += 1;
        self.n += 1;
        // Segment boundaries at exact multiples of rate/150, so long tracks do not drift.
        let boundary = (self.segments.len() as u64 + 1) * self.rate as u64 / SEGMENTS_PER_SECOND as u64;
        if self.n >= boundary {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.count == 0 {
            return;
        }
        let c = self.count as f64;
        let rms = |v: f64| (v / c).sqrt() as f32;
        self.segments.push(Segment {
            peak: self.peak.min(1.0),
            rms: rms(self.acc[0]),
            low: rms(self.acc[1]),
            mid: rms(self.acc[2]),
            high: rms(self.acc[3]),
        });
        self.acc = [0.0; 4];
        self.peak = 0.0;
        self.count = 0;
    }

    pub fn finish(mut self) -> Analysis {
        self.flush();
        Analysis {
            duration_ms: (self.n * 1000 / self.rate.max(1) as u64) as u32,
            segments: self.segments,
            sample_rate: self.rate,
            bits: None,
        }
    }
}

/// Decodes a file and measures it. Undecodable packets are skipped, like players do.
#[cfg(test)]
pub fn analyse(path: &Path) -> Result<Analysis, String> {
    analyse_with_sound(path, false).map(|(a, _)| a)
}

/// Decodes a file and measures it; `keep_sound` also returns the sound beat analysis listens to
/// (mono, at [`crate::beats::RATE`]).
pub fn analyse_with_sound(path: &Path, keep_sound: bool) -> Result<(Analysis, Vec<f32>), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("cannot open audio: {e}"))?;
    let mut format = probed.format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or("no audio track")?;
    let track_id = track.id;
    let rate = track.codec_params.sample_rate.ok_or("unknown sample rate")?;
    let bits = track.codec_params.bits_per_sample;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("unsupported codec: {e}"))?;
    let mut meter = Meter::new(rate);
    let mut sound = keep_sound.then(|| crate::beats::Resampler::new(rate));
    let mut buf: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(format!("read error: {e}")),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("decode error: {e}")),
        };
        let spec = *decoded.spec();
        let channels = spec.channels.count().max(1);
        let b = buf.get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, spec));
        if (b.capacity() as u64) < decoded.capacity() as u64 * channels as u64 {
            *b = SampleBuffer::new(decoded.capacity() as u64, spec);
        }
        b.copy_interleaved_ref(decoded);
        for frame in b.samples().chunks(channels) {
            let x = frame.iter().sum::<f32>() / channels as f32;
            meter.push(x);
            if let Some(s) = &mut sound {
                s.push(x);
            }
        }
    }
    Ok((Analysis { bits, ..meter.finish() }, sound.map(|s| s.finish()).unwrap_or_default()))
}

/// Scaling from measurements to the players' integer ranges: value = gain * x^power, clamped.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    pub gain: f32,
    pub power: f32,
}

impl Curve {
    pub fn apply(&self, x: f32, max: u8) -> u8 {
        (self.gain * x.max(0.0).powf(self.power)).round().clamp(0.0, max as f32) as u8
    }
}

/// The fitted scalings (see the calibration test and docs/RESEARCH.md).
#[derive(Debug, Clone, Copy)]
pub struct Scaling {
    pub height: Curve,
    pub whiteness: Curve,
    pub red: Curve,
    pub green: Curve,
    pub blue: Curve,
}

/// Fitted on 20 tracks of the author's library against rekordbox 6 (December 2026). Mean absolute
/// error vs rekordbox, and vs always guessing rekordbox's average: height 1.2 of 31 (7.3), whiteness
/// 1.2 of 7 (1.8), red 0.8 (2.6), green 0.6 (1.4), blue 0.7 (1.9).
pub const SCALING: Scaling = Scaling {
    height: Curve { gain: 30.58, power: 2.0 },
    whiteness: Curve { gain: 12.44, power: 0.58 },
    red: Curve { gain: 6.64, power: 2.15 },
    green: Curve { gain: 5.46, power: 0.88 },
    blue: Curve { gain: 15.13, power: 0.80 },
};

/// Each band relative to the segment's strongest band: rekordbox colours by balance, not loudness.
fn bands(s: &Segment) -> [f32; 3] {
    let m = s.low.max(s.mid).max(s.high);
    if m > 0.0 {
        [s.low / m, s.mid / m, s.high / m]
    } else {
        [0.0; 3]
    }
}

/// Share of a segment's energy in the highs: brighter sound draws whiter.
fn brightness(s: &Segment) -> f32 {
    let total = s.low + s.mid + s.high;
    if total > 0.0 {
        s.high / total
    } else {
        0.0
    }
}

/// Columns of a preview: the track split into `n` equal parts, each the loudest of its segments.
fn columns(segs: &[Segment], n: usize) -> Vec<Segment> {
    (0..n)
        .map(|c| {
            let (a, b) = (c * segs.len() / n, ((c + 1) * segs.len() / n).max(c * segs.len() / n + 1));
            segs.get(a..b.min(segs.len())).unwrap_or(&[]).iter().fold(Segment::default(), |m, s| Segment {
                peak: m.peak.max(s.peak),
                rms: m.rms.max(s.rms),
                low: m.low.max(s.low),
                mid: m.mid.max(s.mid),
                high: m.high.max(s.high),
            })
        })
        .collect()
}

pub fn encode(a: &Analysis, k: &Scaling) -> Waveforms {
    let blue = |s: &Segment| (k.whiteness.apply(brightness(s), 7) << 5) | k.height.apply(s.peak, 31);
    let color = |s: &Segment| {
        let [r, g, b] = bands(s);
        (k.red.apply(r, 7) as u16) << 13
            | (k.green.apply(g, 7) as u16) << 10
            | (k.blue.apply(b, 7) as u16) << 7
            | (k.height.apply(s.peak, 31) as u16) << 2
    };
    let segs = &a.segments;
    let preview: Vec<u8> = columns(segs, 400).iter().map(blue).collect();
    let tiny: Vec<u8> = columns(segs, 100).iter().map(|s| k.height.apply(s.peak, 31) / 2).collect();
    let color_preview: Vec<u8> = columns(segs, 1200)
        .iter()
        .flat_map(|s| {
            let w = (brightness(s) * 255.0).round() as u8;
            let all = (k.height.apply(s.rms.max(s.peak * 0.5), 31) as u32 * 127 / 31) as u8;
            let scale = |c: &Curve, x: f32| (c.apply(x, 7) as u32 * 127 / 7) as u8;
            let [r, g, b] = bands(s);
            [w, w, all, scale(&k.red, r), scale(&k.green, g), scale(&k.blue, b)]
        })
        .collect();
    Waveforms {
        preview: Some(preview),
        tiny: Some(tiny),
        detail: Some(segs.iter().map(blue).collect()),
        color_preview: Some(color_preview),
        color_detail: Some(segs.iter().map(color).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, rate: u32, seconds: f32, amp: f32) -> Analysis {
        let mut m = Meter::new(rate);
        for i in 0..(rate as f32 * seconds) as usize {
            m.push(amp * (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin());
        }
        m.finish()
    }

    #[test]
    fn there_are_150_segments_a_second_without_drift() {
        let a = tone(440.0, 44_100, 10.0, 0.5);
        assert_eq!(a.segments.len(), 1500);
        assert_eq!(a.duration_ms, 10_000);
        let b = tone(440.0, 48_000, 2.0, 0.5);
        assert_eq!(b.segments.len(), 300);
    }

    #[test]
    fn bands_separate_bass_from_treble() {
        let bass = tone(60.0, 44_100, 1.0, 0.8).segments[75];
        let treble = tone(8_000.0, 44_100, 1.0, 0.8).segments[75];
        assert!(bass.low > 5.0 * bass.high, "{bass:?}");
        assert!(treble.high > 5.0 * treble.low, "{treble:?}");
        assert!((bass.peak - 0.8).abs() < 0.02);
    }

    #[test]
    fn encoded_waveforms_have_the_players_sizes_and_ranges() {
        let a = tone(100.0, 44_100, 4.0, 1.0);
        let w = encode(&a, &SCALING);
        assert_eq!(w.preview.as_ref().unwrap().len(), 400);
        assert_eq!(w.tiny.as_ref().unwrap().len(), 100);
        assert_eq!(w.color_preview.as_ref().unwrap().len(), 7200);
        assert_eq!(w.detail.as_ref().unwrap().len(), 600);
        assert!(w.tiny.unwrap().iter().all(|v| *v <= 15));
        assert!(w.color_preview.unwrap().chunks(6).all(|c| c[2..].iter().all(|v| *v <= 127)));
        let loud = w.color_detail.unwrap()[300];
        assert_eq!((loud >> 2) & 31, 31, "full-scale peak draws full height");
        assert!(loud >> 13 > (loud >> 7) & 7, "a 100 Hz tone is redder than it is blue");
    }

    #[test]
    fn silence_draws_nothing() {
        let w = encode(&tone(100.0, 44_100, 1.0, 0.0), &SCALING);
        assert!(w.detail.unwrap().iter().all(|v| *v == 0));
    }

    #[test]
    fn curves_clamp_to_the_range() {
        let c = Curve { gain: 40.0, power: 0.5 };
        assert_eq!(c.apply(1.0, 31), 31);
        assert_eq!(c.apply(0.25, 31), 20);
        assert_eq!(c.apply(-1.0, 31), 0);
    }

    /// Fits SCALING to rekordbox. Needs TORNAMESA_WAVE_ORACLE=<rekordbox share/PIONEER folder>
    /// and TORNAMESA_WAVE_MUSIC=<folder with the same tracks>; TORNAMESA_WAVE_N tracks (default 30).
    /// Prints the best curve per channel and how far it is from rekordbox. Skipped otherwise.
    #[test]
    fn calibrate_against_rekordbox() {
        let (Ok(oracle), Ok(music)) = (std::env::var("TORNAMESA_WAVE_ORACLE"), std::env::var("TORNAMESA_WAVE_MUSIC")) else { return };
        let want: usize = std::env::var("TORNAMESA_WAVE_N").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
        let mut by_name: std::collections::HashMap<String, Vec<std::path::PathBuf>> = Default::default();
        for e in walkdir::WalkDir::new(&music).into_iter().flatten() {
            if e.file_type().is_file() && crate::audio::is_audio(e.path()) {
                by_name.entry(e.file_name().to_string_lossy().to_lowercase()).or_default().push(e.into_path());
            }
        }
        // (our measurement, rekordbox value) pairs per channel
        let mut pairs: std::collections::BTreeMap<&str, Vec<(f32, u8)>> = Default::default();
        let mut used = 0;
        for e in walkdir::WalkDir::new(&oracle).into_iter().flatten() {
            if used >= want || e.file_name() != "ANLZ0000.EXT" {
                continue;
            }
            let ext = std::fs::read(e.path()).unwrap();
            let secs = crate::anlz::sections(&ext);
            let body = |name: &[u8; 4]| secs.iter().find(|(n, _)| n == name).map(|(_, s)| &s[u32::from_be_bytes([s[4], s[5], s[6], s[7]]) as usize..]);
            let (Some(pp), Some(pwv5), Some(pwv3)) = (body(b"PPTH"), body(b"PWV5"), body(b"PWV3")) else { continue };
            let units: Vec<u16> = pp.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            let path = String::from_utf16_lossy(&units).trim_end_matches('\0').to_string();
            let name = path.rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase();
            let Some([file]) = by_name.get(&name).map(Vec::as_slice) else { continue };
            let Ok(a) = analyse(file) else { continue };
            let n = a.segments.len().min(pwv5.len() / 2).min(pwv3.len());
            if n < 150 * 30 || (a.segments.len() as i64 - (pwv5.len() / 2) as i64).abs() > 150 {
                continue; // a different edit of the song, or misaligned
            }
            used += 1;
            for i in (0..n).step_by(3) {
                let s = a.segments[i];
                let v = u16::from_be_bytes([pwv5[2 * i], pwv5[2 * i + 1]]);
                let [r, g, bl] = bands(&s);
                pairs.entry("height").or_default().push((s.peak, ((v >> 2) & 31) as u8));
                pairs.entry("red").or_default().push((r, (v >> 13) as u8));
                pairs.entry("green").or_default().push((g, ((v >> 10) & 7) as u8));
                pairs.entry("blue").or_default().push((bl, ((v >> 7) & 7) as u8));
                pairs.entry("whiteness").or_default().push((brightness(&s), pwv3[i] >> 5));
                pairs.entry("blue waveform height").or_default().push((s.peak, pwv3[i] & 31));
            }
        }
        eprintln!("calibration: {used} tracks matched");
        assert!(used > 0, "no track matched by file name and length");
        for (name, p) in &pairs {
            let max = p.iter().map(|x| x.1).max().unwrap_or(0).max(1);
            let max = if max > 15 { 31 } else { 7 };
            let mut best = (f64::MAX, Curve { gain: 1.0, power: 1.0 });
            for pi in 0..=40 {
                let power = 0.05 + pi as f32 * 0.075;
                for gi in 0..=120 {
                    let gain = max as f32 * 0.25 * 1.04f32.powi(gi);
                    let c = Curve { gain, power };
                    let err: f64 = p.iter().map(|(x, t)| (c.apply(*x, max) as f64 - *t as f64).abs()).sum::<f64>() / p.len() as f64;
                    if err < best.0 {
                        best = (err, c);
                    }
                }
            }
            let mean: f64 = p.iter().map(|x| x.1 as f64).sum::<f64>() / p.len() as f64;
            // Baseline: always answering rekordbox's average value.
            let base: f64 = p.iter().map(|x| (x.1 as f64 - mean.round()).abs()).sum::<f64>() / p.len() as f64;
            eprintln!(
                "  {name:<24} gain {:>8.2} power {:.2}  mean abs error {:.2} of 0..{max} (constant guess {base:.2})",
                best.1.gain, best.1.power, best.0
            );
        }
    }
}
