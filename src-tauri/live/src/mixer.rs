//! The mixer: volume, three-band EQ, filter, crossfader and the final limiter.
use std::f32::consts::PI;

/// A control that glides to its new value in a few milliseconds, so turning it never clicks.
#[derive(Clone, Copy)]
pub struct Smooth {
    pub now: f32,
    pub to: f32,
    step: f32,
}

impl Smooth {
    pub fn new(value: f32, rate: f32) -> Self {
        Smooth { now: value, to: value, step: 1.0 - (-1.0 / (0.005 * rate)).exp() }
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        self.now += (self.to - self.now) * self.step;
        if (self.to - self.now).abs() < 1e-5 {
            self.now = self.to;
        }
        self.now
    }

    pub fn skip(&mut self, frames: usize) -> f32 {
        for _ in 0..frames {
            self.next();
        }
        self.now
    }
}

#[derive(Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [[f32; 2]; 2],
}

#[derive(Clone, Copy)]
enum Band {
    Low,
    Mid,
    High,
}

impl Biquad {
    const FLAT: Biquad = Biquad { b: [1.0, 0.0, 0.0], a: [0.0; 2], z: [[0.0; 2]; 2] };

    /// The well-known "Audio EQ Cookbook" shapes: two shelves and a wide bell.
    fn tune(&mut self, band: Band, db: f32, rate: f32) {
        let (hz, q) = match band {
            Band::Low => (250.0, 0.707),
            Band::Mid => (1_000.0, 0.5),
            Band::High => (3_000.0, 0.707),
        };
        let a = 10f32.powf(db / 40.0);
        let (sin, cos) = (2.0 * PI * hz / rate).sin_cos();
        let alpha = sin / (2.0 * q);
        let s = 2.0 * a.sqrt() * alpha;
        let (b, a0, a) = match band {
            Band::Low => (
                [a * ((a + 1.0) - (a - 1.0) * cos + s), 2.0 * a * ((a - 1.0) - (a + 1.0) * cos), a * ((a + 1.0) - (a - 1.0) * cos - s)],
                (a + 1.0) + (a - 1.0) * cos + s,
                [-2.0 * ((a - 1.0) + (a + 1.0) * cos), (a + 1.0) + (a - 1.0) * cos - s],
            ),
            Band::High => (
                [a * ((a + 1.0) + (a - 1.0) * cos + s), -2.0 * a * ((a - 1.0) + (a + 1.0) * cos), a * ((a + 1.0) + (a - 1.0) * cos - s)],
                (a + 1.0) - (a - 1.0) * cos + s,
                [2.0 * ((a - 1.0) - (a + 1.0) * cos), (a + 1.0) - (a - 1.0) * cos - s],
            ),
            Band::Mid => ([1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a], 1.0 + alpha / a, [-2.0 * cos, 1.0 - alpha / a]),
        };
        self.b = b.map(|x| x / a0);
        self.a = a.map(|x| x / a0);
    }

    #[inline]
    fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        std::array::from_fn(|c| {
            let z = &mut self.z[c];
            let y = self.b[0] * x[c] + z[0];
            z[0] = self.b[1] * x[c] - self.a[0] * y + z[1];
            z[1] = self.b[2] * x[c] - self.a[1] * y;
            y
        })
    }
}

/// One knob: left takes away the highs, right takes away the lows, the middle does nothing.
#[derive(Clone, Copy, Default)]
struct Filter {
    z: [[f32; 2]; 2],
}

impl Filter {
    #[inline]
    fn run(&mut self, x: [f32; 2], g: f32, wet: f32, high_pass: bool) -> [f32; 2] {
        const K: f32 = 1.1;
        std::array::from_fn(|c| {
            let z = &mut self.z[c];
            let high = (x[c] - (K + g) * z[0] - z[1]) / (1.0 + g * (g + K));
            let band = g * high + z[0];
            let low = g * band + z[1];
            z[0] = g * high + band;
            z[1] = g * band + low;
            x[c] + ((if high_pass { high } else { low }) - x[c]) * wet
        })
    }
}

/// What one mixer channel does to its deck. Knobs go from -1 to 1 with 0 in the middle.
pub struct Channel {
    pub trim: Smooth,
    pub fader: Smooth,
    pub eq: [Smooth; 3],
    pub filter: Smooth,
    /// Headphone button.
    pub cue: bool,
    /// Crossfader side: -1 left, 0 always on, 1 right.
    pub side: i8,
    bands: [Biquad; 3],
    tuned: [f32; 3],
    sweep: Filter,
    rate: f32,
}

/// EQ knob to decibels: -1 is as good as off, 1 is +6 dB.
fn eq_db(knob: f32) -> f32 {
    if knob >= 0.0 { knob * 6.0 } else { -40.0 * knob * knob }
}

impl Channel {
    pub fn new(rate: f32) -> Self {
        let s = |v| Smooth::new(v, rate);
        Channel { trim: s(1.0), fader: s(1.0), eq: [s(0.0); 3], filter: s(0.0), cue: false, side: 0, bands: [Biquad::FLAT; 3], tuned: [0.0; 3], sweep: Filter::default(), rate }
    }

    /// Trim, EQ and filter, in place: what the headphones hear.
    pub fn shape(&mut self, sound: &mut [[f32; 2]]) {
        for (i, band) in [Band::Low, Band::Mid, Band::High].into_iter().enumerate() {
            let db = eq_db(self.eq[i].skip(sound.len()));
            if db != self.tuned[i] {
                self.tuned[i] = db;
                self.bands[i].tune(band, db, self.rate);
            }
        }
        let knob = self.filter.skip(sound.len());
        // Low-pass from 20 kHz down to 80 Hz, high-pass from 20 Hz up to 8 kHz.
        let hz = if knob < 0.0 { 20_000.0 * (80.0f32 / 20_000.0).powf(-knob) } else { 20.0 * (8_000.0f32 / 20.0).powf(knob) };
        let g = (PI * hz.min(self.rate * 0.45) / self.rate).tan();
        let wet = (knob.abs() * 20.0).min(1.0);
        for x in sound {
            let trim = self.trim.next();
            let mut y = x.map(|v| v * trim);
            for (band, db) in self.bands.iter_mut().zip(self.tuned) {
                if db != 0.0 || band.z != [[0.0; 2]; 2] {
                    y = band.run(y);
                }
            }
            *x = self.sweep.run(y, g, wet, knob >= 0.0);
        }
        self.bands.iter_mut().for_each(|b| settle(&mut b.z));
        settle(&mut self.sweep.z);
    }
}

/// Numbers this small are silence, but they make processors many times slower.
fn settle(z: &mut [[f32; 2]; 2]) {
    z.iter_mut().flatten().filter(|v| v.abs() < 1e-15).for_each(|v| *v = 0.0);
}

/// How loud a channel is for a crossfader position from -1 to 1: constant power, full in the middle.
pub fn crossfade(position: f32, side: i8) -> f32 {
    let away = match side {
        0 => return 1.0,
        s if s < 0 => position.max(0.0),
        _ => (-position).max(0.0),
    };
    if away >= 1.0 { 0.0 } else { (away * PI / 2.0).cos() }
}

/// Turns the master down for a moment when it would distort.
pub struct Limiter {
    gain: f32,
    release: f32,
}

impl Limiter {
    pub const CEILING: f32 = 0.98;

    pub fn new(rate: f32) -> Self {
        Limiter { gain: 1.0, release: 1.0 - (-1.0 / (0.15 * rate)).exp() }
    }

    #[inline]
    pub fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.gain += (1.0 - self.gain) * self.release;
        let peak = x[0].abs().max(x[1].abs());
        if peak * self.gain > Self::CEILING {
            self.gain = Self::CEILING / peak;
        }
        x.map(|v| v * self.gain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const RATE: f32 = 48_000.0;

    /// How much a channel changes a tone, in decibels.
    fn effect(hz: f32, set: impl Fn(&mut Channel)) -> f32 {
        let mut c = Channel::new(RATE);
        set(&mut c);
        let mut power = 0.0;
        for block in 0..750 {
            let mut x: [[f32; 2]; 64] = std::array::from_fn(|i| [((block * 64 + i) as f32 * hz * 2.0 * PI / RATE).sin(); 2]);
            c.shape(&mut x);
            if block >= 375 {
                power += x.iter().map(|x| x[0] * x[0]).sum::<f32>();
            }
        }
        10.0 * (power / (375.0 * 64.0) * 2.0).max(1e-12).log10()
    }

    #[test]
    fn the_middle_position_changes_nothing() {
        for hz in [40.0, 1_000.0, 12_000.0] {
            assert!(effect(hz, |_| ()).abs() < 0.05);
        }
        let mut c = Channel::new(RATE);
        let mut x = [[0.25, -0.5]; 8];
        c.shape(&mut x);
        assert_eq!(x, [[0.25, -0.5]; 8]);
    }

    #[test]
    fn each_eq_knob_works_on_its_own_band() {
        let down = |i: usize| move |c: &mut Channel| c.eq[i].to = -1.0;
        assert!(effect(50.0, down(0)) < -30.0 && effect(8_000.0, down(0)).abs() < 1.0);
        assert!(effect(1_000.0, down(1)) < -30.0);
        assert!(effect(12_000.0, down(2)) < -30.0 && effect(60.0, down(2)).abs() < 1.0);
        assert!((effect(12_000.0, |c| c.eq[2].to = 1.0) - 6.0).abs() < 0.5);
    }

    #[test]
    fn the_filter_knob_removes_highs_then_lows() {
        assert!(effect(5_000.0, |c| c.filter.to = -0.7) < -20.0 && effect(60.0, |c| c.filter.to = -0.7).abs() < 2.0);
        assert!(effect(60.0, |c| c.filter.to = 0.7) < -20.0 && effect(12_000.0, |c| c.filter.to = 0.7).abs() < 2.0);
    }

    #[test]
    fn the_crossfader_is_full_in_the_middle_and_silent_at_the_far_end() {
        assert_eq!([(-1.0, -1), (0.0, -1), (1.0, -1), (-1.0, 1), (0.0, 1), (1.0, 1), (1.0, 0)].map(|(p, s)| crossfade(p, s)), [1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn the_limiter_never_lets_a_peak_through() {
        let mut l = Limiter::new(RATE);
        assert!((0..48_000).all(|i| l.run([(i as f32 * 0.05).sin() * 3.0; 2])[0].abs() <= Limiter::CEILING + 1e-5));
        assert_eq!(Limiter::new(RATE).run([0.5, 0.5]), [0.5, 0.5]);
    }
}
