//! Automix: plays a list of songs by itself, mixing each into the next with the normal deck controls,
//! so everything it does shows on the screen and can be taken over by hand.
use crate::live::{lock, session, DeckAction, Live, Session};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tauri::Emitter;
use tornamesa_live::mix::{edges, hands, plan, Hands, Kind, Plan};
use tornamesa_live::Track;

/// How long the new song takes to come back to its own tempo, in seconds.
const GLIDE_S: f64 = 20.0;

/// What the screen shows about automix.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoNow {
    /// Songs still to come after the ones on the decks.
    left: usize,
    /// Seconds of the playing song until the next change.
    wait: Option<f64>,
    mixing: bool,
    /// Songs that could not be opened, newest last.
    skipped: Vec<String>,
}

/// Shared between the window and the automix thread.
#[derive(Default)]
pub struct Auto {
    pub now: Option<AutoNow>,
    /// Which start this is: an older thread stops when it changes.
    turn: u64,
    soon: bool,
}

struct Change {
    plan: Plan,
    old: usize,
    /// The new song has been told to play.
    entered: bool,
    /// And the sound card has done it, which takes a moment.
    heard: bool,
}

type Load<'a> = &'a mut dyn FnMut(usize, &str) -> Result<(), String>;

#[derive(Default)]
pub struct Mixer {
    queue: VecDeque<String>,
    change: Option<Change>,
    /// The song each deck finished with: it is replaced, never played again.
    over: [Option<Weak<Track>>; 2],
    /// Start and end of the music, per deck, for the track they were measured on.
    edges: [Option<(Weak<Track>, (f64, f64))>; 2],
    /// Deck and tempo it is coming back from.
    glide: Option<(usize, f64)>,
    skipped: Vec<String>,
    started: bool,
}

fn same(w: &Weak<Track>, t: &Arc<Track>) -> bool {
    std::ptr::eq(w.as_ptr(), Arc::as_ptr(t))
}

impl Mixer {
    pub fn new(songs: Vec<String>) -> Self {
        Mixer { queue: songs.into(), ..Default::default() }
    }

    fn edges(&mut self, deck: usize, t: &Arc<Track>) -> (f64, f64) {
        match &self.edges[deck] {
            Some((w, e)) if same(w, t) => *e,
            _ => {
                let e = edges(t);
                self.edges[deck] = Some((Arc::downgrade(t), e));
                e
            }
        }
    }

    /// Puts the next song that opens on a deck. False when the list is empty.
    fn fill(&mut self, deck: usize, load: Load) -> bool {
        while let Some(path) = self.queue.pop_front() {
            match load(deck, &path) {
                Ok(()) => {
                    self.over[deck] = None;
                    return true;
                }
                Err(e) => self.skipped.push(format!("{}: {e}", path.rsplit(['/', '\\']).next().unwrap_or(&path))),
            }
        }
        false
    }

    /// One look at the decks; call it about 100 times a second. Returns what to show, or `None` when
    /// automix is finished or somebody took over.
    pub fn step(&mut self, s: &Session, dt: f64, soon: &mut bool, load: Load) -> Result<Option<AutoNow>, String> {
        let show = |m: &Self, wait, mixing| Ok(Some(AutoNow { left: m.queue.len(), wait, mixing, skipped: m.skipped.clone() }));
        if let Some(c) = self.change.take() {
            return if self.mix(s, c)? { show(self, None, true) } else { show(self, None, false) };
        }
        let playing = [0, 1].map(|d| s.running(d).0);
        let old = match playing {
            [true, _] => 0,
            [_, true] => 1,
            _ if !self.started => {
                // Nothing plays yet: begin with a song that is already waiting, or the first of the list.
                let ready = (0..2).find(|d| s.track(*d).is_some_and(|t| s.seconds(*d) < t.len() as f64 / t.rate as f64 - 1.0));
                let deck = ready.unwrap_or(0);
                if ready.is_none() && !self.fill(deck, load) {
                    return Ok(None);
                }
                if ready.is_none() {
                    if let Some(t) = s.track(deck) {
                        let from = self.edges(deck, &t).0;
                        s.deck(deck, DeckAction::Seek(from))?;
                    }
                }
                set(s, deck, Hands::NEUTRAL)?;
                s.deck(deck, DeckAction::Play)?;
                self.started = true;
                return show(self, None, false);
            }
            _ => {
                let ended = (0..2).find(|d| s.track(*d).is_some_and(|t| s.seconds(*d) >= t.len() as f64 / t.rate as f64 - 0.5));
                match ended {
                    // The song ran out before the next was ready.
                    Some(d) if self.fresh(s, 1 - d).is_some() => {
                        set(s, 1 - d, Hands::NEUTRAL)?;
                        s.deck(1 - d, DeckAction::Play)?;
                    }
                    Some(d) if self.fill(1 - d, load) => {}
                    Some(_) => return Ok(None),
                    // Paused by hand: wait.
                    None => {}
                }
                return show(self, None, false);
            }
        };
        self.started = true;
        let new = 1 - old;
        if playing[new] {
            // Somebody is mixing by hand.
            return show(self, None, false);
        }
        self.glide(s, dt)?;
        let Some(track) = s.track(old) else { return show(self, None, false) };
        let next = match self.fresh(s, new) {
            Some(t) => t,
            None => {
                if self.glide.is_none() && !self.fill(new, load) {
                    // The last song: let it play out.
                    return Ok(None);
                }
                return show(self, None, false);
            }
        };
        let (a, b, at) = (self.edges(old, &track), self.edges(new, &next), s.seconds(old));
        let plan = plan(&track, a, at, &next, b, *soon);
        let wait = (plan.from - at) / s.tempo(old).max(0.1);
        if wait > 0.02 {
            return show(self, Some(wait), false);
        }
        *soon = false;
        self.glide = None;
        self.change = Some(Change { plan, old, entered: false, heard: false });
        show(self, None, true)
    }

    /// The track on a deck, unless it was already played.
    fn fresh(&self, s: &Session, deck: usize) -> Option<Arc<Track>> {
        s.track(deck).filter(|t| !self.over[deck].as_ref().is_some_and(|w| same(w, t)))
    }

    /// Carries a change on; false when it is done.
    fn mix(&mut self, s: &Session, mut c: Change) -> Result<bool, String> {
        let (old, new, p) = (c.old, 1 - c.old, c.plan);
        let still = s.running(old).0;
        c.heard |= c.entered && s.running(new).0;
        if c.heard && !s.running(new).0 {
            // The new song was stopped by hand: leave everything as it is.
            return Ok(false);
        }
        let x = if still { ((s.seconds(old) - p.from) / (p.to - p.from)).clamp(0.0, 1.0) } else { 1.0 };
        let (a, b) = hands(p.kind, x);
        if !c.entered && (p.kind != Kind::Cut || x >= 1.0) {
            set(s, new, b)?;
            s.deck(new, DeckAction::Seek(p.enter))?;
            if p.kind == Kind::Blend {
                s.deck(new, DeckAction::Sync(true))?;
            } else {
                s.deck(new, DeckAction::Tempo(1.0))?;
            }
            s.deck(new, DeckAction::Play)?;
            c.entered = true;
        }
        set(s, old, a)?;
        if c.entered {
            set(s, new, b)?;
        }
        if x < 1.0 {
            self.change = Some(c);
            return Ok(true);
        }
        s.deck(old, DeckAction::Pause)?;
        self.over[old] = s.track(old).as_ref().map(Arc::downgrade);
        if p.kind == Kind::Blend {
            let tempo = s.tempo(new);
            s.deck(new, DeckAction::Sync(false))?;
            self.glide = Some((new, tempo));
        }
        // The fader of a stopped deck can go back without a sound once it has faded.
        set(s, old, Hands { fader: 0.0, ..Hands::NEUTRAL })?;
        Ok(false)
    }

    /// Brings the song back to its own tempo, too slowly to notice.
    fn glide(&mut self, s: &Session, dt: f64) -> Result<(), String> {
        let Some((deck, from)) = self.glide else { return Ok(()) };
        let now = s.tempo(deck);
        let by = (from - 1.0).abs() * dt / GLIDE_S;
        let next = if now > 1.0 { (now - by).max(1.0) } else { (now + by).min(1.0) };
        if next == now || (next - 1.0).abs() < 1e-6 {
            self.glide = None;
        }
        s.deck(deck, DeckAction::Tempo(next))
    }
}

/// Moves the controls that are not already there.
fn set(s: &Session, deck: usize, h: Hands) -> Result<(), String> {
    let now = s.hands(deck);
    for (is, want, action) in [
        (now.fader, h.fader, DeckAction::Fader(h.fader)),
        (now.low, h.low, DeckAction::Low(h.low)),
        (now.high, h.high, DeckAction::High(h.high)),
        (now.filter, h.filter, DeckAction::Filter(h.filter)),
        (now.vocals, h.vocals, DeckAction::Vocals(h.vocals)),
    ] {
        if is != want {
            s.deck(deck, action)?;
        }
    }
    Ok(())
}

/// Starts mixing these songs, in this order. An empty list stops automix; the music goes on.
#[tauri::command]
pub fn automix(app: tauri::AppHandle, live: tauri::State<'_, Live>, songs: Vec<String>) -> Result<(), String> {
    let s = session(&live)?;
    let turn = {
        let mut a = lock(&s.auto);
        (a.turn, a.soon) = (a.turn + 1, false);
        a.now = (!songs.is_empty()).then(AutoNow::default);
        a.turn
    };
    if songs.is_empty() {
        return Ok(());
    }
    let s = Arc::downgrade(&s);
    std::thread::Builder::new().name("automix".into()).spawn(move || run(&app, &s, Mixer::new(songs), turn)).map(drop).map_err(|e| e.to_string())
}

/// Starts the change to the next song at the next bar.
#[tauri::command]
pub fn automix_now(live: tauri::State<'_, Live>) -> Result<(), String> {
    lock(&session(&live)?.auto).soon = true;
    Ok(())
}

fn run(app: &tauri::AppHandle, session: &Weak<Session>, mut mixer: Mixer, turn: u64) {
    let mut last = std::time::Instant::now();
    while let Some(s) = session.upgrade() {
        let mut soon = {
            let a = lock(&s.auto);
            if a.turn != turn {
                return;
            }
            a.soon
        };
        let asked = soon;
        let dt = last.elapsed().as_secs_f64().min(0.1);
        last = std::time::Instant::now();
        let now = mixer.step(&s, dt, &mut soon, &mut |deck, path| {
            let loaded = crate::live::load_song(app, &s, deck, path.to_string())?;
            let _ = app.emit("live-loaded", (deck, loaded));
            Ok(())
        });
        let mut a = lock(&s.auto);
        if a.turn != turn {
            return;
        }
        if asked && !soon {
            a.soon = false;
        }
        a.now = now.unwrap_or(None);
        if a.now.is_none() {
            return;
        }
        drop(a);
        drop(s);
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tornamesa_live::mix::match_speed;
    use tornamesa_live::{Engine, Grid, Output};

    const RATE: u32 = 48_000;

    /// A click on each beat over a steady tone.
    fn song(seconds: f64, bpm: f64, hz: f64) -> Arc<Track> {
        let step = 60.0 / bpm;
        let sound = (0..(seconds * RATE as f64) as usize)
            .map(|i| {
                let t = i as f64 / RATE as f64;
                let click = if (t / step).fract() * step < 0.002 { 14_000.0 } else { 0.0 };
                [((t * hz * std::f64::consts::TAU).sin() * 5_000.0 + click) as i16; 2]
            })
            .collect();
        Arc::new(Track::new(RATE, sound, Grid::steady(0.0, bpm)))
    }

    /// Runs automix on a real engine without a sound card, 100 looks for each second of music.
    fn play(s: &Session, e: &mut Engine, m: &mut Mixer, seconds: f64, songs: &[Arc<Track>], mut each: impl FnMut(&AutoNow, &[Output])) -> bool {
        let mut out = vec![Output::default(); 480];
        for _ in 0..(seconds * 100.0) as usize {
            e.process(480, |i, o| out[i] = *o);
            let mut load = |deck: usize, name: &str| match name.parse::<usize>() {
                Ok(i) => {
                    s.put(deck, songs[i].clone());
                    Ok(())
                }
                Err(_) => Err("not a song".to_string()),
            };
            match m.step(s, 0.01, &mut false, &mut load).unwrap() {
                Some(now) => each(&now, &out),
                None => return false,
            }
        }
        true
    }

    #[test]
    fn three_songs_are_mixed_on_the_beat_without_a_gap() {
        let (s, mut e) = Session::silent_with_engine();
        let songs = [song(60.0, 120.0, 220.0), song(70.0, 124.0, 330.0), song(50.0, 90.0, 440.0)];
        let mut m = Mixer::new(vec!["0".into(), "broken".into(), "1".into(), "2".into()]);
        let (mut quiet, mut worst, mut together, mut skipped) = (0, 0.0f64, 0, vec![]);
        let more = play(&s, &mut e, &mut m, 170.0, &songs, |now, out| {
            skipped.clone_from(&now.skipped);
            let loud = out.iter().map(|o| o.master[0].abs()).fold(0.0, f32::max);
            // A cut filters the old song away on purpose; everywhere else the music goes on.
            let cut = now.mixing && !(s.running(0).0 && s.running(1).0);
            quiet += (loud < 0.02 && !cut) as i32;
            if s.running(0).0 && s.running(1).0 && s.running(1).1 && s.seconds(1) > 0.2 {
                together += 1;
                let beat = s.seconds(0) * 2.0 - s.seconds(1) * 124.0 / 60.0;
                worst = worst.max((beat - beat.round()).abs());
            }
        });
        assert!(!more, "stops after the last song has started and the list is empty");
        assert!(quiet < 5, "{quiet} hundredths of a second of silence");
        assert!(together > 1_400, "a long blend, not {together}");
        assert!(worst < 0.02, "{worst} beats apart");
        assert_eq!(skipped, ["broken: not a song"]);
        e.process(4_800, |_, _| ());
        // The third song is far slower: it starts at its own tempo on deck 1.
        assert!(s.running(0).0 && !s.running(1).0 && (s.tempo(0) - 1.0).abs() < 1e-6);
        assert_eq!(s.hands(0), Hands::NEUTRAL);
    }

    #[test]
    fn the_new_song_comes_back_to_its_own_tempo() {
        let (s, mut e) = Session::silent_with_engine();
        let songs = [song(40.0, 120.0, 220.0), song(90.0, 124.0, 330.0)];
        let mut m = Mixer::new(vec!["0".into(), "1".into()]);
        let mut slowest = 1.0f64;
        play(&s, &mut e, &mut m, 75.0, &songs, |_, _| {
            if s.running(1).0 {
                slowest = slowest.min(s.tempo(1));
            }
        });
        e.process(4_800, |_, _| ());
        assert!((slowest - match_speed(120.0, 124.0)).abs() < 1e-6);
        assert!((s.tempo(1) - 1.0).abs() < 1e-6, "{}", s.tempo(1));
    }

    #[test]
    fn a_pause_by_hand_is_respected() {
        let (s, mut e) = Session::silent_with_engine();
        let songs = [song(60.0, 120.0, 220.0), song(60.0, 120.0, 330.0)];
        let mut m = Mixer::new(vec!["0".into(), "1".into()]);
        assert!(play(&s, &mut e, &mut m, 5.0, &songs, |_, _| ()));
        s.deck(0, DeckAction::Pause).unwrap();
        assert!(play(&s, &mut e, &mut m, 5.0, &songs, |_, _| ()));
        assert!(!s.running(0).0 && !s.running(1).0);
    }
}
