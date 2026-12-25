//! Eight pads that play short sounds over the music.
use crate::{track::Interpolator, Track};
use std::sync::Arc;

pub const PADS: usize = 8;

pub enum PadCmd {
    Load(Arc<Track>),
    Clear,
    /// Starts the sound, from the beginning when it is already playing.
    Play,
    Stop,
    Loop(bool),
}

/// One run through a sound. A run that ends early fades, so it does not click.
#[derive(Clone, Copy, Default)]
struct Voice {
    pos: f64,
    amp: f32,
    to: f32,
}

#[derive(Default)]
struct Pad {
    track: Option<Arc<Track>>,
    looped: bool,
    now: Voice,
    before: Voice,
}

pub struct Sampler {
    pads: [Pad; PADS],
    rate: f64,
    fade: f32,
}

impl Sampler {
    pub fn new(out_rate: f64) -> Self {
        Sampler { pads: Default::default(), rate: out_rate, fade: 1.0 / (0.005 * out_rate as f32) }
    }

    /// Does something to a pad; hands back a sound that is no longer used, to be freed elsewhere.
    pub fn apply(&mut self, pad: usize, cmd: PadCmd) -> Option<Arc<Track>> {
        let p = self.pads.get_mut(pad)?;
        match cmd {
            PadCmd::Load(t) => {
                (p.now, p.before) = Default::default();
                return p.track.replace(t);
            }
            PadCmd::Clear => {
                (p.now, p.before) = Default::default();
                return p.track.take();
            }
            PadCmd::Play => {
                p.before = Voice { to: 0.0, ..p.now };
                p.now = Voice { pos: 0.0, amp: 1.0, to: 1.0 };
            }
            PadCmd::Stop => p.now.to = 0.0,
            PadCmd::Loop(on) => p.looped = on,
        }
        None
    }

    /// Pads that sound now, one bit each.
    pub fn playing(&self) -> u32 {
        self.pads.iter().enumerate().filter(|(_, p)| p.track.is_some() && p.now.to > 0.0).map(|(i, _)| 1 << i).sum()
    }

    /// Adds the pads to `out`.
    pub fn render(&mut self, out: &mut [[f32; 2]], read: &Interpolator) {
        for p in &mut self.pads {
            let Some(t) = &p.track else { continue };
            let (step, len) = (t.rate as f64 / self.rate, t.len() as f64);
            for (v, looped) in [(&mut p.now, p.looped), (&mut p.before, false)] {
                for o in out.iter_mut() {
                    if v.amp <= 0.0 && v.to <= 0.0 {
                        break;
                    }
                    let x = read.read(t, v.pos, &[1.0; 4]);
                    (o[0], o[1]) = (o[0] + x[0] * v.amp, o[1] + x[1] * v.amp);
                    v.amp += (v.to - v.amp).clamp(-self.fade, self.fade);
                    v.pos += step;
                    if v.pos >= len {
                        if looped && len > 0.0 {
                            v.pos -= len;
                        } else {
                            *v = Voice::default();
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Grid;

    fn sampler() -> (Sampler, Interpolator) {
        let mut s = Sampler::new(1_000.0);
        s.apply(2, PadCmd::Load(Arc::new(Track::new(1_000, vec![[16_384; 2]; 500], Grid::default()))));
        (s, Interpolator::default())
    }
    fn run(s: &mut Sampler, r: &Interpolator, n: usize) -> Vec<f32> {
        let mut out = vec![[0.0; 2]; n];
        s.render(&mut out, r);
        out.iter().map(|o| o[0]).collect()
    }

    #[test]
    fn a_pad_plays_once_or_goes_round() {
        let (mut s, r) = sampler();
        assert!(run(&mut s, &r, 10).iter().all(|x| *x == 0.0), "silent until it is hit");
        s.apply(2, PadCmd::Play);
        assert_eq!(s.playing(), 0b100);
        let x = run(&mut s, &r, 700);
        assert!((x[250] - 0.5).abs() < 0.01 && x[600] == 0.0);
        assert_eq!(s.playing(), 0);
        s.apply(2, PadCmd::Loop(true));
        s.apply(2, PadCmd::Play);
        assert!((run(&mut s, &r, 700)[650] - 0.5).abs() < 0.01);
    }

    #[test]
    fn stopping_and_hitting_again_do_not_click() {
        let (mut s, r) = sampler();
        s.apply(2, PadCmd::Play);
        run(&mut s, &r, 250);
        s.apply(2, PadCmd::Stop);
        let x = run(&mut s, &r, 20);
        assert!(x.windows(2).all(|w| (w[1] - w[0]).abs() < 0.11) && x[19] == 0.0, "{x:?}");
        assert!(s.apply(2, PadCmd::Clear).is_some() && s.apply(9, PadCmd::Play).is_none());
    }
}
