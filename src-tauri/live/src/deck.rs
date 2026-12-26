//! One deck: plays a track at any speed, with key lock, cue, loops, jumps and scratching.
use crate::mixer::Smooth;
use crate::track::{Interpolator, Track};
use std::sync::Arc;

/// Length of the short crossfade that hides a jump, and of the fade when starting or stopping.
const JUMP_S: f64 = 0.004;
/// Key lock: how far the sound may drift from where the deck really is, and the crossfade that brings it back.
const DRIFT_S: f64 = 0.010;
const SPLICE_S: f64 = 0.010;
/// Outside these speeds key lock sounds worse than the pitch change, so it steps aside.
const LOCKABLE: std::ops::RangeInclusive<f64> = 0.5..=2.0;

pub struct Deck {
    pub track: Option<Arc<Track>>,
    pub playing: bool,
    /// 1.0 is the song's own tempo.
    pub tempo: f64,
    /// Temporary push or pull on top of the tempo: 0.02 is 2% faster.
    pub bend: f64,
    /// Speed while a hand is on the record.
    pub scratch: Option<f64>,
    pub key_lock: bool,
    pub quantize: bool,
    pub stems: [Smooth; 4],
    /// Small correction added by sync.
    pub pull: f64,
    /// Main cue point, in frames.
    pub cue: f64,
    /// Loop start and end, in frames.
    pub looping: Option<(f64, f64)>,
    out_rate: f64,
    /// Where the deck is, in frames of the track.
    pos: f64,
    /// Where the sound is read. Differs from `pos` only with key lock.
    head: f64,
    speed: f64,
    amp: f32,
    /// Holding cue: playing only until it is released.
    preview: bool,
    /// The sound before a jump, still fading out: read position, volume.
    old: (f64, f32),
    fade: usize,
    fade_len: usize,
}

impl Deck {
    pub fn new(out_rate: f64) -> Self {
        Deck {
            track: None,
            playing: false,
            tempo: 1.0,
            bend: 0.0,
            scratch: None,
            key_lock: true,
            quantize: true,
            stems: [Smooth::new(1.0, out_rate as f32); 4],
            pull: 0.0,
            cue: 0.0,
            looping: None,
            out_rate,
            pos: 0.0,
            head: 0.0,
            speed: 0.0,
            amp: 0.0,
            preview: false,
            old: (0.0, 0.0),
            fade: 0,
            fade_len: 1,
        }
    }

    /// Swaps the track and returns the old one, which must be freed on another thread.
    pub fn load(&mut self, track: Option<Arc<Track>>, cue_s: f64) -> Option<Arc<Track>> {
        let old = std::mem::replace(&mut self.track, track);
        (self.playing, self.preview, self.looping, self.scratch) = (false, false, None, None);
        (self.bend, self.pull, self.amp, self.fade) = (0.0, 0.0, 0.0, 0);
        self.cue = self.frames(cue_s);
        (self.pos, self.head) = (self.cue, self.cue);
        old
    }

    fn rate(&self) -> f64 {
        self.track.as_ref().map_or(self.out_rate, |t| t.rate as f64)
    }

    fn frames(&self, s: f64) -> f64 {
        (s * self.rate()).clamp(0.0, self.track.as_ref().map_or(0.0, |t| t.len() as f64))
    }

    pub fn seconds(&self) -> f64 {
        self.pos / self.rate()
    }

    pub fn beat(&self) -> Option<f64> {
        self.track.as_ref()?.grid()?.beat_at(self.seconds())
    }

    /// The song's own tempo here, without the deck's speed.
    pub fn bpm(&self) -> Option<f64> {
        self.track.as_ref()?.grid()?.bpm_at(self.seconds())
    }

    /// The closest beat to a position, when quantize is on and there is a grid.
    fn snap(&self, pos: f64) -> f64 {
        let beat = self.track.as_ref().filter(|_| self.quantize).and_then(|t| t.grid()?.nearest(pos / t.rate as f64));
        beat.filter(|b| *b >= 0.0).map_or(pos, |s| self.frames(s))
    }

    fn splice(&mut self, head: f64, seconds: f64) {
        self.old = (self.head, self.amp);
        self.head = head;
        self.fade_len = (seconds * self.out_rate) as usize;
        self.fade = self.fade_len;
    }

    fn go(&mut self, pos: f64) {
        self.pos = pos;
        self.splice(pos, JUMP_S);
    }

    /// Moves to an exact time.
    pub fn seek(&mut self, s: f64) {
        self.go(self.frames(s));
    }

    /// Hot cue: with quantize on, a playing deck stays on the beat it was on.
    pub fn jump(&mut self, s: f64) {
        let mut to = self.frames(s);
        if let (true, true, Some(grid), Some(now)) = (self.quantize, self.playing, self.track.as_ref().and_then(|t| t.grid()), self.beat()) {
            let off = now - now.round();
            if let Some(there) = grid.beat_at(s).and_then(|b| grid.time_of(b + off)) {
                to = self.frames(there);
            }
        }
        self.looping = self.looping.filter(|(a, b)| (*a..*b).contains(&to));
        self.go(to);
    }

    /// Moves by a number of beats.
    pub fn skip_beats(&mut self, beats: f64) {
        let to = self.track.as_ref().zip(self.beat()).and_then(|(t, b)| t.grid()?.time_of(b + beats));
        if let Some(to) = to {
            self.looping = None;
            self.seek(to);
        }
    }

    pub fn play(&mut self) {
        self.preview = false;
        self.playing = self.track.as_ref().is_some_and(|t| self.pos < t.len() as f64);
    }

    pub fn pause(&mut self) {
        (self.playing, self.preview) = (false, false);
    }

    fn back_to_cue(&mut self) {
        self.go(self.cue);
        self.amp = 0.0;
        self.pause();
    }

    /// The cue button, as on club players: goes back when playing, plays while held when on the
    /// cue point, and otherwise puts the cue point here.
    pub fn cue_down(&mut self) {
        if self.playing {
            self.back_to_cue();
        } else if (self.pos - self.cue).abs() < self.rate() * 0.02 {
            self.play();
            self.preview = self.playing;
        } else {
            self.cue = self.snap(self.pos);
            self.go(self.cue);
        }
    }

    pub fn cue_up(&mut self) {
        if self.preview {
            self.back_to_cue();
        }
    }

    /// Loops this many beats from here, or from the closest beat with quantize on.
    pub fn loop_beats(&mut self, beats: f64) {
        let Some(t) = &self.track else { return };
        let start = self.snap(self.pos);
        let Some(grid) = t.grid() else { return };
        let end = grid.beat_at(start / t.rate as f64).and_then(|b| grid.time_of(b + beats));
        if let Some(end) = end.map(|s| s * t.rate as f64).filter(|e| *e <= t.len() as f64) {
            self.looping = Some((start, end));
        }
    }

    /// Halves or doubles the loop.
    pub fn scale_loop(&mut self, by: f64) {
        if let Some((a, b)) = self.looping {
            let len = (b - a) * by;
            // Shorter than 5 ms is a tone, not a loop.
            if len > self.rate() * 0.005 && a + len <= self.track.as_ref().map_or(0.0, |t| t.len() as f64) {
                self.looping = Some((a, a + len));
                if self.pos >= a + len && self.pos < b {
                    self.go(a + (self.pos - a) % len);
                }
            }
        }
    }

    /// The best place near `pos` to continue the sound now at `head`: where the wave looks most alike.
    fn match_wave(&self, t: &Track) -> f64 {
        const SKIP: i64 = 4;
        let sound = t.sound();
        let mono = |i: i64| usize::try_from(i).ok().and_then(|i| sound.get(i)).map_or(0.0, |f| (f[0] as i32 + f[1] as i32) as f32);
        let points = (SPLICE_S * t.rate as f64) as i64 / SKIP;
        let from = self.head as i64;
        let score = |at: i64| {
            let (mut dot, mut power) = (0.0f32, 1.0f32);
            for k in 0..points {
                let (a, b) = (mono(from + k * SKIP), mono(at + k * SKIP));
                dot += a * b;
                power += b * b;
            }
            dot / power.sqrt()
        };
        let best = |middle: i64, reach: i64, step: i64| {
            (-reach..=reach).map(|k| middle + k * step).map(|at| (score(at), at)).max_by(|a, b| a.0.total_cmp(&b.0)).map_or(middle, |b| b.1)
        };
        let reach = (DRIFT_S * t.rate as f64) as i64 / SKIP;
        let rough = best(self.pos as i64, reach, SKIP);
        best(rough, SKIP - 1, 1) as f64 + self.head.fract()
    }

    /// Fills `out` with the next frames.
    pub fn render(&mut self, out: &mut [[f32; 2]], read: &Interpolator) {
        let Some(track) = self.track.take() else { return out.fill([0.0; 2]) };
        let base = track.rate as f64 / self.out_rate;
        let glide = 1.0 - (-1.0 / (0.002 * self.out_rate)).exp();
        let ramp = (1.0 / (JUMP_S * self.out_rate)) as f32;
        for x in out {
            let volume = std::array::from_fn(|i| self.stems[i].next());
            let moving = self.playing || self.scratch.is_some();
            if !moving && self.amp == 0.0 && self.fade == 0 {
                *x = [0.0; 2];
                continue;
            }
            let target = self.scratch.unwrap_or(self.tempo * (1.0 + self.bend + self.pull));
            if self.amp == 0.0 {
                self.speed = target;
            } else if moving {
                self.speed += (target - self.speed) * glide;
                if (target - self.speed).abs() < 1e-9 {
                    self.speed = target;
                }
            }
            let lock = self.key_lock && self.scratch.is_none() && LOCKABLE.contains(&self.speed);
            if self.fade == 0 {
                if !lock && self.head != self.pos {
                    self.splice(self.pos, JUMP_S);
                } else if lock && (self.pos - self.head).abs() > DRIFT_S * track.rate as f64 {
                    let to = self.match_wave(&track);
                    self.splice(to, SPLICE_S);
                }
            }
            self.amp = if moving { (self.amp + ramp).min(1.0) } else { (self.amp - ramp).max(0.0) };
            // A record held still is silent.
            let still = if self.scratch.is_some() { (self.speed.abs() * 20.0).min(1.0) as f32 } else { 1.0 };
            let old_part = self.fade as f32 / self.fade_len as f32;
            let mut y = read.read(&track, self.head, &volume).map(|v| v * self.amp * still * (1.0 - old_part));
            if self.fade > 0 && self.old.1 > 0.0 {
                let o = read.read(&track, self.old.0, &volume);
                y = [y[0] + o[0] * self.old.1 * old_part, y[1] + o[1] * self.old.1 * old_part];
            }
            self.fade = self.fade.saturating_sub(1);
            *x = y;

            // While a stopped deck's last sound fades, the deck itself stays where it was put.
            let step = base * self.speed;
            self.old.0 += if lock { base } else { step };
            if self.amp == 0.0 {
                continue;
            }
            let was = self.pos;
            self.pos += step;
            let jumped = self.head != was;
            self.head = if lock {
                self.head + base
            } else if jumped {
                self.head + step
            } else {
                self.pos
            };
            if let Some((a, b)) = self.looping {
                if was < b && self.pos >= b {
                    self.pos -= b - a;
                    self.splice(self.head - (b - a), JUMP_S);
                }
            }
            if self.pos < 0.0 {
                (self.pos, self.head) = (0.0, 0.0);
            } else if self.pos >= track.len() as f64 {
                self.pos = track.len() as f64;
                self.pause();
            }
        }
        self.track = Some(track);
    }
}
