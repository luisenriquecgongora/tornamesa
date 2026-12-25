//! The engine: four decks, the mixer and sync. [`engine`] makes the two halves: a [`Control`]
//! for the app and an [`Engine`] for the sound card's thread.
use crate::sampler::{PadCmd, Sampler, PADS};
use crate::deck::Deck;
use crate::mixer::{crossfade, Channel, Limiter, Smooth};
use crate::track::{Interpolator, Stem, Track};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;

pub const DECKS: usize = 4;
/// Frames worked on at once; commands take effect between blocks.
const BLOCK: usize = 64;
/// Sync closes a gap in about a second, never changing speed by more than this.
const MAX_PULL: f64 = 0.03;

pub enum DeckCmd {
    /// The track and its main cue point in seconds.
    Load(Arc<Track>, f64),
    Eject,
    Play,
    Pause,
    CueDown,
    CueUp,
    Seek(f64),
    HotCue(f64),
    SkipBeats(f64),
    Tempo(f64),
    Bend(f64),
    /// Speed of the hand on the record, or `None` when it lets go.
    Scratch(Option<f64>),
    KeyLock(bool),
    Quantize(bool),
    Sync(bool),
    LoopBeats(f64),
    LoopScale(f64),
    LoopOff,
    Stem(Stem, f32),
    Trim(f32),
    Fader(f32),
    /// 0 low, 1 mid, 2 high; -1 to 1.
    Eq(usize, f32),
    Filter(f32),
    Headphones(bool),
    Side(i8),
}

pub enum Cmd {
    Deck(usize, DeckCmd),
    Pad(usize, PadCmd),
    /// Volume of all pads together.
    Sampler(f32),
    Crossfader(f32),
    Master(f32),
    PhonesVolume(f32),
    /// 0 hears only the decks with the headphone button on, 1 only the master.
    PhonesMix(f32),
}

/// One frame of everything the engine makes. A console with its own mixer takes `decks`.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Output {
    pub master: [f32; 2],
    pub phones: [f32; 2],
    pub decks: [[f32; 2]; DECKS],
}

#[derive(Default)]
struct Shared {
    decks: [SharedDeck; DECKS],
    master: AtomicU32,
    pads: AtomicU32,
}

#[derive(Default)]
struct SharedDeck {
    seconds: AtomicU64,
    tempo: AtomicU64,
    cue: AtomicU64,
    looping: [AtomicU64; 2],
    level: AtomicU32,
    playing: AtomicBool,
    synced: AtomicBool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeckState {
    pub seconds: f64,
    pub tempo: f64,
    pub cue: f64,
    pub looping: Option<(f64, f64)>,
    /// Loudest sample since the last look, 0 to 1.
    pub level: f32,
    pub playing: bool,
    pub synced: bool,
}

/// The app's half. Dropping it is safe at any time.
pub struct Control {
    commands: Producer<Cmd>,
    done: Consumer<Arc<Track>>,
    shared: Arc<Shared>,
}

impl Control {
    /// Sends a command; false when the sound card has stopped asking for sound and the queue is full.
    pub fn send(&mut self, cmd: Cmd) -> bool {
        self.tidy();
        self.commands.push(cmd).is_ok()
    }

    pub fn deck(&mut self, deck: usize, cmd: DeckCmd) -> bool {
        self.send(Cmd::Deck(deck, cmd))
    }

    /// Frees tracks the engine no longer uses. Freeing is slow, so the sound thread never does it.
    pub fn tidy(&mut self) {
        while self.done.pop().is_ok() {}
    }

    /// Where a deck is, without touching its level meter.
    pub fn seconds(&self, deck: usize) -> f64 {
        f64::from_bits(self.shared.decks[deck].seconds.load(Relaxed))
    }

    pub fn tempo(&self, deck: usize) -> f64 {
        f64::from_bits(self.shared.decks[deck].tempo.load(Relaxed))
    }

    /// (playing, synced, looping), without touching the level meter.
    pub fn running(&self, deck: usize) -> (bool, bool, bool) {
        let d = &self.shared.decks[deck];
        (d.playing.load(Relaxed), d.synced.load(Relaxed), d.looping[1].load(Relaxed) != 0)
    }

    pub fn state(&self, deck: usize) -> DeckState {
        let d = &self.shared.decks[deck];
        let get = |a: &AtomicU64| f64::from_bits(a.load(Relaxed));
        let (a, b) = (get(&d.looping[0]), get(&d.looping[1]));
        DeckState {
            seconds: get(&d.seconds),
            tempo: get(&d.tempo),
            cue: get(&d.cue),
            looping: (b > a).then_some((a, b)),
            level: f32::from_bits(d.level.swap(0, Relaxed)),
            playing: d.playing.load(Relaxed),
            synced: d.synced.load(Relaxed),
        }
    }

    /// Pads that sound now, one bit each.
    pub fn pads(&self) -> u32 {
        self.shared.pads.load(Relaxed)
    }

    pub fn master_level(&self) -> f32 {
        f32::from_bits(self.shared.master.swap(0, Relaxed))
    }
}

/// The sound card's half.
pub struct Engine {
    decks: [Deck; DECKS],
    channels: [Channel; DECKS],
    sync: [bool; DECKS],
    /// How far from the other deck's beat a synced deck was put by hand, in beats.
    offset: [f64; DECKS],
    crossfader: Smooth,
    master: Smooth,
    phones_volume: Smooth,
    phones_mix: Smooth,
    limiters: [Limiter; 2],
    sampler: Sampler,
    sampler_volume: Smooth,
    commands: Consumer<Cmd>,
    done: Producer<Arc<Track>>,
    shared: Arc<Shared>,
    read: Interpolator,
    block: [Output; BLOCK],
    used: usize,
}

pub fn engine(out_rate: u32) -> (Control, Engine) {
    let (commands, take) = RingBuffer::new(1024);
    // As many as could ever be waiting, so handing a track back never fails.
    let (give, done) = RingBuffer::new(1024 + DECKS + PADS);
    let shared = Arc::new(Shared::default());
    let rate = out_rate as f32;
    let engine = Engine {
        decks: std::array::from_fn(|_| Deck::new(out_rate as f64)),
        channels: std::array::from_fn(|_| Channel::new(rate)),
        sync: [false; DECKS],
        offset: [0.0; DECKS],
        crossfader: Smooth::new(0.0, rate),
        master: Smooth::new(1.0, rate),
        phones_volume: Smooth::new(1.0, rate),
        phones_mix: Smooth::new(0.0, rate),
        limiters: [Limiter::new(rate), Limiter::new(rate)],
        sampler: Sampler::new(out_rate as f64),
        sampler_volume: Smooth::new(1.0, rate),
        commands: take,
        done: give,
        shared: shared.clone(),
        read: Interpolator::default(),
        block: [Output::default(); BLOCK],
        used: BLOCK,
    };
    engine.publish();
    (Control { commands, done, shared }, engine)
}

/// Distance between two beat positions, ignoring whole beats: -0.5 to 0.5.
fn apart(a: f64, b: f64) -> f64 {
    (a - b) - (a - b).round()
}

impl Engine {
    /// Makes `frames` frames and hands each one to `write` with its index.
    pub fn process(&mut self, frames: usize, mut write: impl FnMut(usize, &Output)) {
        for i in 0..frames {
            if self.used == BLOCK {
                self.make_block();
                self.used = 0;
            }
            write(i, &self.block[self.used]);
            self.used += 1;
        }
    }

    fn apply(&mut self, cmd: Cmd) {
        let (i, cmd) = match cmd {
            Cmd::Deck(i, cmd) if i < DECKS => (i, cmd),
            Cmd::Deck(..) => return,
            Cmd::Pad(i, cmd) => {
                if let Some(old) = self.sampler.apply(i, cmd) {
                    let _ = self.done.push(old);
                }
                return;
            }
            Cmd::Sampler(v) => return self.sampler_volume.to = v.clamp(0.0, 1.0),
            Cmd::Crossfader(v) => return self.crossfader.to = v.clamp(-1.0, 1.0),
            Cmd::Master(v) => return self.master.to = v.clamp(0.0, 1.0),
            Cmd::PhonesVolume(v) => return self.phones_volume.to = v.clamp(0.0, 1.0),
            Cmd::PhonesMix(v) => return self.phones_mix.to = v.clamp(0.0, 1.0),
        };
        let (d, c) = (&mut self.decks[i], &mut self.channels[i]);
        match cmd {
            DeckCmd::Load(track, cue) => {
                if let Some(old) = d.load(Some(track), cue) {
                    let _ = self.done.push(old);
                }
            }
            DeckCmd::Eject => {
                if let Some(old) = d.load(None, 0.0) {
                    let _ = self.done.push(old);
                }
            }
            DeckCmd::Play => {
                d.play();
                self.align(i);
            }
            DeckCmd::Pause => d.pause(),
            DeckCmd::CueDown => d.cue_down(),
            DeckCmd::CueUp => d.cue_up(),
            DeckCmd::Seek(s) => {
                d.seek(s);
                self.align(i);
            }
            DeckCmd::HotCue(s) => d.jump(s),
            DeckCmd::SkipBeats(b) => d.skip_beats(b),
            DeckCmd::Tempo(t) => {
                // Moving the tempo by hand takes the deck out of sync.
                self.sync[i] = false;
                (d.tempo, d.pull) = (t.clamp(0.1, 4.0), 0.0);
            }
            DeckCmd::Bend(b) => d.bend = b.clamp(-0.5, 0.5),
            DeckCmd::Scratch(s) => d.scratch = s.map(|s| s.clamp(-20.0, 20.0)),
            DeckCmd::KeyLock(on) => d.key_lock = on,
            DeckCmd::Quantize(on) => d.quantize = on,
            DeckCmd::Sync(on) => {
                self.sync[i] = on;
                d.pull = 0.0;
                self.align(i);
            }
            DeckCmd::LoopBeats(b) => d.loop_beats(b.clamp(1.0 / 32.0, 64.0)),
            DeckCmd::LoopScale(by) => d.scale_loop(by),
            DeckCmd::LoopOff => d.looping = None,
            DeckCmd::Stem(s, v) => d.stems[s as usize].to = v.clamp(0.0, 1.0),
            DeckCmd::Trim(v) => c.trim.to = v.clamp(0.0, 4.0),
            DeckCmd::Fader(v) => c.fader.to = v.clamp(0.0, 1.0),
            DeckCmd::Eq(band, v) => {
                if let Some(eq) = c.eq.get_mut(band) {
                    eq.to = v.clamp(-1.0, 1.0);
                }
            }
            DeckCmd::Filter(v) => c.filter.to = v.clamp(-1.0, 1.0),
            DeckCmd::Headphones(on) => c.cue = on,
            DeckCmd::Side(s) => c.side = s.signum(),
        }
    }

    /// The deck a synced deck follows: a playing one, best of all one that follows nobody.
    fn leader(&self, i: usize) -> Option<usize> {
        let ready = |k: &usize| *k != i && self.decks[*k].playing && self.decks[*k].bpm().is_some();
        (0..DECKS).filter(ready).find(|k| !self.sync[*k]).or_else(|| (0..i).find(ready))
    }

    /// The speed that matches the leader, and how far this deck is behind it in beats.
    fn target(&self, i: usize) -> Option<(f64, f64)> {
        let (d, l) = (&self.decks[i], &self.decks[self.leader(i)?]);
        let (lead, own) = (l.bpm()? * l.tempo, d.bpm()?);
        // 87 and 174 beats per minute belong together: use whichever multiple is closest.
        let times = [0.5, 1.0, 2.0].into_iter().min_by(|a, b| (lead * a / own).ln().abs().total_cmp(&(lead * b / own).ln().abs()))?;
        Some((lead * times / own, apart(l.beat()? * times, d.beat()?)))
    }

    /// Puts a synced, playing deck on the leader's beat at once.
    fn align(&mut self, i: usize) {
        self.offset[i] = 0.0;
        if !self.sync[i] || !self.decks[i].playing {
            return;
        }
        if let Some((tempo, behind)) = self.target(i) {
            let d = &mut self.decks[i];
            d.tempo = tempo;
            if let (true, Some(bpm)) = (behind.abs() > 0.002, d.bpm()) {
                let to = d.seconds() + behind * 60.0 / bpm;
                // There is nothing before the start of a song: take the next beat instead.
                d.seek(if to < 0.0 { to + 60.0 / bpm } else { to });
            }
        }
    }

    fn follow(&mut self, i: usize) {
        if !self.sync[i] {
            return;
        }
        let Some((tempo, behind)) = self.target(i) else { return self.decks[i].pull = 0.0 };
        let d = &mut self.decks[i];
        d.tempo = tempo;
        d.pull = 0.0;
        if d.bend != 0.0 || d.scratch.is_some() || !d.playing {
            // Moved by hand: keep the new distance.
            self.offset[i] = behind;
        } else if let Some(bpm) = d.bpm() {
            d.pull = (apart(behind, self.offset[i]) * 60.0 / bpm).clamp(-MAX_PULL, MAX_PULL);
        }
    }

    fn make_block(&mut self) {
        while let Ok(cmd) = self.commands.pop() {
            self.apply(cmd);
        }
        for i in 0..DECKS {
            self.follow(i);
        }
        self.block = [Output::default(); BLOCK];
        let fade = self.crossfader.now;
        let fade_step = (self.crossfader.skip(BLOCK) - fade) / BLOCK as f32;
        let mut sound = [[0.0f32; 2]; BLOCK];
        for (i, (d, c)) in self.decks.iter_mut().zip(&mut self.channels).enumerate() {
            if d.track.is_none() {
                continue;
            }
            d.render(&mut sound, &self.read);
            for (out, x) in self.block.iter_mut().zip(&sound) {
                out.decks[i] = *x;
            }
            c.shape(&mut sound);
            let mut peak = 0.0f32;
            for (n, (out, x)) in self.block.iter_mut().zip(&sound).enumerate() {
                let v = c.fader.next() * crossfade(fade + fade_step * n as f32, c.side);
                for side in 0..2 {
                    out.master[side] += x[side] * v;
                    out.phones[side] += if c.cue { x[side] } else { 0.0 };
                    peak = peak.max(x[side].abs());
                }
            }
            raise(&self.shared.decks[i].level, peak);
        }
        sound = [[0.0; 2]; BLOCK];
        self.sampler.render(&mut sound, &self.read);
        for (out, x) in self.block.iter_mut().zip(&sound) {
            let v = self.sampler_volume.next();
            for side in 0..2 {
                out.master[side] += x[side] * v;
                // A console that mixes by itself gets the pads on its last channel.
                out.decks[DECKS - 1][side] += x[side] * v;
            }
        }
        self.shared.pads.store(self.sampler.playing(), Relaxed);
        let mut peak = 0.0f32;
        for out in &mut self.block {
            let (m, v, mix) = (self.master.next(), self.phones_volume.next(), self.phones_mix.next());
            let full = out.master;
            out.master = self.limiters[0].run(full.map(|x| x * m));
            out.phones = self.limiters[1].run(std::array::from_fn(|s| (out.phones[s] * (1.0 - mix) + full[s] * mix) * v));
            peak = peak.max(out.master[0].abs()).max(out.master[1].abs());
        }
        raise(&self.shared.master, peak);
        self.publish();
    }

    fn publish(&self) {
        for (i, (d, s)) in self.decks.iter().zip(&self.shared.decks).enumerate() {
            let set = |a: &AtomicU64, v: f64| a.store(v.to_bits(), Relaxed);
            let rate = d.track.as_ref().map_or(1.0, |t| t.rate as f64);
            set(&s.seconds, d.seconds());
            set(&s.tempo, d.tempo);
            set(&s.cue, d.cue / rate);
            let (a, b) = d.looping.unwrap_or_default();
            set(&s.looping[0], a / rate);
            set(&s.looping[1], b / rate);
            s.playing.store(d.playing, Relaxed);
            s.synced.store(self.sync[i], Relaxed);
        }
    }
}

fn raise(level: &AtomicU32, peak: f32) {
    if peak > f32::from_bits(level.load(Relaxed)) {
        level.store(peak.to_bits(), Relaxed);
    }
}
