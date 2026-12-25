//! Playing: connects the DJ engine (`live/`) to the window. Loads songs with their cues and
//! grid, and splits them into stems in the background while they play. Never writes to the music drive.
use crate::{beats, library, serato, tracks, waveform};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use tauri::{Emitter, Manager};
use tornamesa_live::{
    load,
    output::{self, Bus, Playing},
    sampler::{PadCmd, PADS},
    stems::Separator,
    track::BLOCK,
    Cmd, Control, DeckCmd, Grid, Mark, Stem, Track, DECKS,
};

#[derive(Default)]
pub struct Live(Arc<Mutex<Option<Arc<Session>>>>);

impl Live {
    /// Another handle on the same session, for work on other threads.
    pub fn share(&self) -> Live {
        Live(self.0.clone())
    }
}

/// Whether any deck plays: heavy work waits until it does not.
pub fn playing(live: &Live) -> bool {
    lock(&live.0).as_ref().is_some_and(|s| (0..DECKS).any(|d| s.running(d).0))
}

/// One open sound card with its decks.
pub struct Session {
    control: Mutex<Control>,
    playing: Option<Playing>,
    decks: Mutex<[Option<Arc<Track>>; DECKS]>,
    /// Where every knob and switch stands, whoever moved it: the screen or a console.
    desk: Mutex<Desk>,
    /// Pads whose sound goes round and round.
    round: Mutex<[bool; PADS]>,
    /// Hot cues of the loaded songs, for a console's pads.
    cues: Mutex<[Vec<HotCue>; DECKS]>,
    pub auto: Mutex<crate::automix::Auto>,
    /// Why stems do not work, if they do not.
    stem_error: Mutex<Option<String>>,
}

/// The settings of one deck and its mixer channel. Knobs go from -1 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeckDesk {
    trim: f32,
    high: f32,
    mid: f32,
    low: f32,
    filter: f32,
    fader: f32,
    vocals: f32,
    drums: f32,
    bass: f32,
    other: f32,
    /// Reach of the tempo slider in percent.
    pub range: f64,
    key_lock: bool,
    quantize: bool,
    headphones: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Desk {
    pub decks: [DeckDesk; DECKS],
    crossfader: f32,
    master: f32,
    phones_volume: f32,
    phones_mix: f32,
    sampler: f32,
}

impl Default for Desk {
    fn default() -> Self {
        let deck = DeckDesk {
            trim: 0.0,
            high: 0.0,
            mid: 0.0,
            low: 0.0,
            filter: 0.0,
            fader: 1.0,
            vocals: 1.0,
            drums: 1.0,
            bass: 1.0,
            other: 1.0,
            range: 8.0,
            key_lock: true,
            quantize: true,
            headphones: false,
        };
        // Below full, so two loud songs together do not lean on the limiter.
        Desk { decks: [deck; DECKS], crossfader: 0.0, master: 0.8, phones_volume: 0.8, phones_mix: 0.0, sampler: 0.8 }
    }
}

/// A thread that panicked while holding a lock must not stop the music.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn session(live: &Live) -> Result<Arc<Session>, String> {
    lock(&live.0).clone().ok_or_else(|| "turn the sound on first".into())
}

#[derive(Serialize)]
pub struct Card {
    id: String,
    name: String,
}

#[tauri::command]
pub async fn live_cards() -> Vec<Card> {
    output::cards().into_iter().map(|c| Card { id: c.id, name: c.name }).collect()
}

#[tauri::command]
pub async fn live_library(app: tauri::AppHandle, folder: String) -> Result<library::Library, String> {
    let cache = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut found = library::read(Path::new(&folder), &|done, total| {
            let _ = app.emit("live-library", (done, total));
        })?;
        crate::analyze::fill(&cache, &mut found.songs);
        Ok(found)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct Opened {
    rate: u32,
    channels: usize,
}

/// Opens a sound card. With `console` each deck gets its own channels and the console mixes;
/// otherwise the app mixes: master on channels 1-2, headphones on 3-4 when the card has them.
#[tauri::command]
pub async fn live_open(app: tauri::AppHandle, live: tauri::State<'_, Live>, card: String, console: bool) -> Result<Opened, String> {
    // The old card has to close first: it may be the same one.
    drop(lock(&live.0).take());
    let buses = if console { (0..DECKS).map(Bus::Deck).collect() } else { vec![Bus::Master, Bus::Phones] };
    let (control, playing) = output::open(&card, buses)?;
    let opened = Opened { rate: playing.rate, channels: playing.channels };
    let s = Arc::new(Session { control: Mutex::new(control), playing: Some(playing), decks: Default::default(), desk: Default::default(), cues: Default::default(), round: Default::default(), auto: Default::default(), stem_error: Mutex::new(None) });
    // Decks on either side of the crossfader, and the mixer as it is drawn.
    let desk = Desk::default();
    for i in 0..DECKS {
        s.deck(i, DeckAction::Side(if i % 2 == 0 { -1 } else { 1 }))?;
    }
    s.mixer(MixerAction::Master(desk.master))?;
    s.mixer(MixerAction::PhonesVolume(desk.phones_volume))?;
    s.mixer(MixerAction::Sampler(desk.sampler))?;
    let models = app.path().resource_dir().map_err(|e| e.to_string())?.join("models").join("spleeter");
    let weak = Arc::downgrade(&s);
    std::thread::Builder::new().name("stems".into()).spawn(move || split_stems(&weak, &models)).map_err(|e| e.to_string())?;
    *lock(&live.0) = Some(s);
    Ok(opened)
}

#[tauri::command]
pub async fn live_close(live: tauri::State<'_, Live>) -> Result<(), String> {
    drop(lock(&live.0).take());
    Ok(())
}

/// The next block without stems from here on, then the ones before; and how soon it is needed.
fn next_block(track: &Track, seconds: f64) -> Option<(usize, usize)> {
    let now = ((seconds * track.rate as f64) as usize / BLOCK).min(track.blocks().saturating_sub(1));
    let ahead = (now..track.blocks()).find(|b| !track.has_stems(*b)).map(|b| (b - now, b));
    ahead.or_else(|| (0..now).rev().find(|b| !track.has_stems(*b)).map(|b| (track.blocks() + now - b, b)))
}

/// Splits what the decks play, most urgent part first, until the session ends.
fn split_stems(session: &Weak<Session>, models: &Path) {
    // Half the processor. The sound itself has a thread that goes before everything else.
    let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(1));
    let separator = match Separator::load(models, threads) {
        Ok(s) => s,
        Err(e) => {
            if let Some(s) = session.upgrade() {
                *lock(&s.stem_error) = Some(e);
            }
            return;
        }
    };
    while let Some(s) = session.upgrade() {
        let tracks = lock(&s.decks).clone();
        let at: [f64; DECKS] = {
            let c = lock(&s.control);
            std::array::from_fn(|i| c.seconds(i))
        };
        // Holding on to the session here would keep the sound card open.
        drop(s);
        let next = tracks.iter().zip(at).filter_map(|(t, at)| t.as_ref().and_then(|t| next_block(t, at).map(|(wait, b)| (wait, b, t)))).min_by_key(|(wait, ..)| *wait);
        match next.map(|(_, b, t)| separator.block(t, b).map(|parts| t.add_stems(b, parts))) {
            Some(Ok(true)) => {}
            Some(Ok(false)) => std::thread::sleep(std::time::Duration::from_millis(200)),
            Some(Err(e)) => {
                if let Some(s) = session.upgrade() {
                    *lock(&s.stem_error) = Some(e);
                }
                return;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

/// The cover picture inside a song's tags, or nothing.
#[tauri::command]
pub async fn live_cover(path: String) -> tauri::ipc::Response {
    let read = move || id3::Tag::read_from_path(path).ok().and_then(|t| t.pictures().next().map(|p| p.data.clone())).unwrap_or_default();
    tauri::ipc::Response::new(tauri::async_runtime::spawn_blocking(read).await.unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotCue {
    index: u8,
    seconds: f64,
    color: [u8; 3],
    name: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Loaded {
    path: String,
    seconds: f64,
    cues: Vec<HotCue>,
    /// (seconds, beats per minute); empty while the beat is still being looked for.
    marks: Vec<(f64, f64)>,
    /// Low, mid and high for every 1/150 second, 0 to 255, as base64.
    wave: String,
}

#[derive(Clone, Serialize)]
struct FoundGrid {
    deck: usize,
    path: String,
    marks: Vec<(f64, f64)>,
}

/// Serato's markers as tempo marks. All but the last say how many beats follow them.
fn marks_from_serato(grid: &[serato::GridMarker]) -> Vec<Mark> {
    use serato::GridMarker::{Beats, Tempo};
    let at = |g: &serato::GridMarker| match g {
        Beats { position_s, .. } | Tempo { position_s, .. } => *position_s as f64,
    };
    grid.iter()
        .enumerate()
        .filter_map(|(i, g)| match g {
            Tempo { bpm, .. } => Some(Mark { at: at(g), bpm: *bpm as f64 }),
            Beats { beats_to_next, .. } => grid.get(i + 1).map(|n| Mark { at: at(g), bpm: *beats_to_next as f64 * 60.0 / (at(n) - at(g)) }),
        })
        .collect()
}

fn pairs(marks: &[Mark]) -> Vec<(f64, f64)> {
    marks.iter().map(|m| (m.at, m.bpm)).collect()
}

/// Three bands per slice, louder parts higher; the square root keeps quiet parts visible.
fn wave(sound: &[[i16; 2]], rate: u32) -> String {
    let mut meter = waveform::Meter::new(rate);
    sound.iter().for_each(|f| meter.push((f[0] as f32 + f[1] as f32) / 65_536.0));
    let to = |v: f32, gain: f32| ((v * gain).sqrt().min(1.0) * 255.0) as u8;
    let bytes: Vec<u8> = meter.finish().segments.iter().flat_map(|s| [to(s.low, 2.0), to(s.mid, 3.0), to(s.high, 5.0)]).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[tauri::command]
pub async fn live_load(app: tauri::AppHandle, live: tauri::State<'_, Live>, deck: usize, path: String) -> Result<Loaded, String> {
    let s = session(&live)?;
    tauri::async_runtime::spawn_blocking(move || load_song(&app, &s, deck, path)).await.map_err(|e| e.to_string())?
}

/// Opens a song and puts it on a deck that is not playing. Takes a second or two.
pub fn load_song(app: &tauri::AppHandle, s: &Arc<Session>, deck: usize, path: String) -> Result<Loaded, String> {
    if deck >= DECKS {
        return Err("no such deck".into());
    }
    if s.running(deck).0 {
        return Err("this deck is playing: stop it before loading another song".into());
    }
    let cache = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let app = app.clone();
    {
        let file = Path::new(&path);
        let ((rate, sound), tags) = rayon::join(|| load::decode(file), || serato::read_file_tags(file)).transpose()?;
        let root = tracks::drive_root(file.parent().unwrap_or(file));
        let rel = file.strip_prefix(&root).unwrap_or(file).to_string_lossy().to_string();
        let stamp = beats::stamp(file);
        let mut marks = marks_from_serato(&tags.grid);
        let as_mark = |g: beats::Grid| vec![Mark { at: g.like_tag(tags.bpm).first_bar_s, bpm: g.like_tag(tags.bpm).bpm }];
        let mut searched = false;
        if marks.is_empty() {
            // Found earlier, while preparing the drive or here.
            let saved = beats::Saved::open(&root).get(&rel, stamp).or_else(|| beats::Saved::open(&cache).get(&path, stamp));
            searched = saved.is_some();
            marks = saved.flatten().map(as_mark).unwrap_or_default();
        }
        let wave = wave(&sound, rate);
        let track = Arc::new(Track::new(rate, sound, Grid::new(marks.clone())));
        let seconds = track.len() as f64 / rate as f64;
        let cues: Vec<HotCue> =
            tags.markers.cues.iter().map(|c| HotCue { index: c.index, seconds: c.position_ms as f64 / 1000.0, color: c.color, name: c.name.clone() }).collect();
        {
            let mut control = lock(&s.control);
            if control.state(deck).playing {
                return Err("this deck started playing: the new song was not loaded".to_string());
            }
            if !control.deck(deck, DeckCmd::Load(track.clone(), 0.0)) {
                return Err("the sound card has stopped".into());
            }
            lock(&s.decks)[deck] = Some(track.clone());
            lock(&s.cues)[deck] = cues.clone();
            // A new song always starts with every stem on.
            for all in [DeckAction::Vocals(1.0), DeckAction::Drums(1.0), DeckAction::Bass(1.0), DeckAction::Other(1.0)] {
                control.deck(deck, all.into());
                lock(&s.desk).decks[deck].note(all);
            }
        }
        if marks.is_empty() && !searched {
            let (path, bpm, s) = (path.clone(), tags.bpm, Arc::downgrade(s));
            std::thread::spawn(move || find_beat(&app, &cache, &s, deck, &track, path, stamp, bpm));
        }
        Ok(Loaded { path, seconds, cues, marks: pairs(&marks), wave })
    }
}

trait Both<A, B> {
    fn transpose(self) -> Result<(A, B), String>;
}
impl<A, B> Both<A, B> for (Result<A, String>, B) {
    fn transpose(self) -> Result<(A, B), String> {
        self.0.map(|a| (a, self.1))
    }
}

/// Listens for the beat of a song that came without a grid, and gives it to the deck.
#[allow(clippy::too_many_arguments)]
fn find_beat(app: &tauri::AppHandle, cache: &Path, session: &Weak<Session>, deck: usize, track: &Track, path: String, stamp: (u64, u64), bpm: Option<f64>) {
    let mut r = beats::Resampler::new(track.rate);
    track.sound().iter().for_each(|f| r.push((f[0] as f32 + f[1] as f32) / 65_536.0));
    let Ok(found) = beats::find(&r.finish(), &AtomicBool::new(false)) else { return };
    let _ = beats::Saved::open(cache).put(&path, stamp, found);
    let marks: Vec<Mark> = found.map(|g| g.like_tag(bpm)).map(|g| Mark { at: g.first_bar_s, bpm: g.bpm }).into_iter().collect();
    track.set_grid(Grid::new(marks.clone()));
    let Some(s) = session.upgrade() else { return };
    let still_there = lock(&s.decks)[deck].as_ref().is_some_and(|t| std::ptr::eq(&**t, track));
    if still_there {
        let _ = app.emit("live-grid", FoundGrid { deck, path, marks: pairs(&marks) });
    }
}

/// What the window can ask of a deck. The names are the ones `src/live.ts` uses.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(tag = "do", content = "value", rename_all = "camelCase")]
pub enum DeckAction {
    Play,
    Pause,
    CueDown,
    CueUp,
    Eject,
    Seek(f64),
    HotCue(f64),
    SkipBeats(f64),
    Tempo(f64),
    Bend(f64),
    Scratch(Option<f64>),
    KeyLock(bool),
    Quantize(bool),
    Sync(bool),
    LoopBeats(f64),
    LoopScale(f64),
    LoopOff,
    Vocals(f32),
    Drums(f32),
    Bass(f32),
    Other(f32),
    /// A knob: the middle changes nothing.
    Trim(f32),
    /// Reach of the tempo slider in percent. Only the screen and consoles care.
    Range(f64),
    Fader(f32),
    Low(f32),
    Mid(f32),
    High(f32),
    Filter(f32),
    Headphones(bool),
    Side(i8),
}

impl From<DeckAction> for DeckCmd {
    fn from(a: DeckAction) -> Self {
        use DeckAction as A;
        match a {
            A::Play => DeckCmd::Play,
            A::Pause => DeckCmd::Pause,
            A::CueDown => DeckCmd::CueDown,
            A::CueUp => DeckCmd::CueUp,
            A::Eject => DeckCmd::Eject,
            A::Seek(v) => DeckCmd::Seek(v),
            A::HotCue(v) => DeckCmd::HotCue(v),
            A::SkipBeats(v) => DeckCmd::SkipBeats(v),
            A::Tempo(v) => DeckCmd::Tempo(v),
            A::Bend(v) => DeckCmd::Bend(v),
            A::Scratch(v) => DeckCmd::Scratch(v),
            A::KeyLock(v) => DeckCmd::KeyLock(v),
            A::Quantize(v) => DeckCmd::Quantize(v),
            A::Sync(v) => DeckCmd::Sync(v),
            A::LoopBeats(v) => DeckCmd::LoopBeats(v),
            A::LoopScale(v) => DeckCmd::LoopScale(v),
            A::LoopOff => DeckCmd::LoopOff,
            A::Vocals(v) => DeckCmd::Stem(Stem::Vocals, v),
            A::Drums(v) => DeckCmd::Stem(Stem::Drums, v),
            A::Bass(v) => DeckCmd::Stem(Stem::Bass, v),
            A::Other(v) => DeckCmd::Stem(Stem::Other, v),
            // The ends are off and four times as strong.
            A::Trim(v) => DeckCmd::Trim(if v < 0.0 { 1.0 + v } else { 1.0 + v * 3.0 }),
            A::Range(_) => unreachable!("handled in Session::deck"),
            A::Fader(v) => DeckCmd::Fader(v),
            A::Low(v) => DeckCmd::Eq(0, v),
            A::Mid(v) => DeckCmd::Eq(1, v),
            A::High(v) => DeckCmd::Eq(2, v),
            A::Filter(v) => DeckCmd::Filter(v),
            A::Headphones(v) => DeckCmd::Headphones(v),
            A::Side(v) => DeckCmd::Side(v),
        }
    }
}

impl DeckDesk {
    fn note(&mut self, a: DeckAction) {
        use DeckAction as A;
        match a {
            A::Trim(v) => self.trim = v,
            A::High(v) => self.high = v,
            A::Mid(v) => self.mid = v,
            A::Low(v) => self.low = v,
            A::Filter(v) => self.filter = v,
            A::Fader(v) => self.fader = v,
            A::Vocals(v) => self.vocals = v,
            A::Drums(v) => self.drums = v,
            A::Bass(v) => self.bass = v,
            A::Other(v) => self.other = v,
            A::Range(v) => self.range = v,
            A::KeyLock(v) => self.key_lock = v,
            A::Quantize(v) => self.quantize = v,
            A::Headphones(v) => self.headphones = v,
            _ => {}
        }
    }
}

impl Session {
    /// A session without a sound card, for tests.
    #[cfg(test)]
    pub fn silent() -> Self {
        Self::silent_with_engine().0
    }

    /// The same with its engine, to hear what would come out.
    #[cfg(test)]
    pub fn silent_with_engine() -> (Self, tornamesa_live::Engine) {
        let (control, engine) = tornamesa_live::engine(48_000);
        let s = Session { control: Mutex::new(control), playing: None, decks: Default::default(), desk: Default::default(), cues: Default::default(), round: Default::default(), auto: Default::default(), stem_error: Mutex::new(None) };
        (s, engine)
    }

    /// Puts a track on a deck, for tests.
    #[cfg(test)]
    pub fn put(&self, deck: usize, track: Arc<Track>) {
        lock(&self.control).deck(deck, DeckCmd::Load(track.clone(), 0.0));
        lock(&self.decks)[deck] = Some(track);
    }

    pub fn track(&self, deck: usize) -> Option<Arc<Track>> {
        lock(&self.decks)[deck].clone()
    }

    pub fn seconds(&self, deck: usize) -> f64 {
        lock(&self.control).seconds(deck)
    }

    pub fn tempo(&self, deck: usize) -> f64 {
        lock(&self.control).tempo(deck)
    }

    /// The controls automix moves.
    pub fn hands(&self, deck: usize) -> tornamesa_live::mix::Hands {
        let d = lock(&self.desk).decks[deck];
        tornamesa_live::mix::Hands { fader: d.fader, low: d.low, high: d.high, filter: d.filter, vocals: d.vocals }
    }

    /// Does something to a deck and remembers where its controls stand.
    pub fn deck(&self, deck: usize, a: DeckAction) -> Result<(), String> {
        if deck >= DECKS {
            return Err("no such deck".into());
        }
        if a == DeckAction::Eject {
            lock(&self.decks)[deck] = None;
        }
        lock(&self.desk).decks[deck].note(a);
        if let DeckAction::Range(_) = a {
            return Ok(());
        }
        let sent = lock(&self.control).deck(deck, a.into());
        sent.then_some(()).ok_or_else(|| "the sound card has stopped".into())
    }

    pub fn mixer(&self, a: MixerAction) -> Result<(), String> {
        let mut desk = lock(&self.desk);
        let cmd = match a {
            MixerAction::Crossfader(v) => (desk.crossfader = v, Cmd::Crossfader(v)).1,
            MixerAction::Master(v) => (desk.master = v, Cmd::Master(v)).1,
            MixerAction::PhonesVolume(v) => (desk.phones_volume = v, Cmd::PhonesVolume(v)).1,
            MixerAction::Sampler(v) => (desk.sampler = v, Cmd::Sampler(v)).1,
            MixerAction::PhonesMix(v) => (desk.phones_mix = v, Cmd::PhonesMix(v)).1,
        };
        drop(desk);
        let sent = lock(&self.control).send(cmd);
        sent.then_some(()).ok_or_else(|| "the sound card has stopped".into())
    }

    pub fn pad(&self, pad: usize, cmd: PadCmd) -> Result<(), String> {
        let sent = lock(&self.control).send(Cmd::Pad(pad, cmd));
        sent.then_some(()).ok_or_else(|| "the sound card has stopped".into())
    }

    /// Hits a pad: a sound that goes round is stopped by the second hit.
    pub fn hit(&self, pad: usize) -> Result<(), String> {
        let sounds = lock(&self.control).pads() & (1 << pad) != 0;
        let round = lock(&self.round)[pad];
        self.pad(pad, if sounds && round { PadCmd::Stop } else { PadCmd::Play })
    }

    pub fn desk(&self) -> Desk {
        *lock(&self.desk)
    }

    /// (playing, synced, looping) of a deck.
    pub fn running(&self, deck: usize) -> (bool, bool, bool) {
        let c = lock(&self.control);
        c.running(deck)
    }

    pub fn hot_cue(&self, deck: usize, index: u8) -> Option<f64> {
        lock(&self.cues)[deck].iter().find(|c| c.index == index).map(|c| c.seconds)
    }
}

#[tauri::command]
pub fn live_deck(live: tauri::State<'_, Live>, deck: usize, action: DeckAction) -> Result<(), String> {
    session(&live)?.deck(deck, action)
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(tag = "do", content = "value", rename_all = "camelCase")]
pub enum MixerAction {
    Crossfader(f32),
    Master(f32),
    PhonesVolume(f32),
    PhonesMix(f32),
    Sampler(f32),
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(tag = "do", content = "value", rename_all = "camelCase")]
pub enum PadAction {
    Hit,
    Stop,
    Clear,
    Loop(bool),
}

#[tauri::command]
pub fn live_pad(live: tauri::State<'_, Live>, pad: usize, action: PadAction) -> Result<(), String> {
    let s = session(&live)?;
    if pad >= PADS {
        return Err("no such pad".into());
    }
    match action {
        PadAction::Hit => s.hit(pad),
        PadAction::Stop => s.pad(pad, PadCmd::Stop),
        PadAction::Clear => s.pad(pad, PadCmd::Clear),
        PadAction::Loop(on) => {
            lock(&s.round)[pad] = on;
            s.pad(pad, PadCmd::Loop(on))
        }
    }
}

/// Longest sound a pad takes, in seconds: longer ones are songs and belong on a deck.
const PAD_S: usize = 120;

#[tauri::command]
pub async fn live_pad_load(live: tauri::State<'_, Live>, pad: usize, path: String) -> Result<(), String> {
    let s = session(&live)?;
    if pad >= PADS {
        return Err("no such pad".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let (rate, sound) = load::decode(Path::new(&path))?;
        if sound.len() > PAD_S * rate as usize {
            return Err(format!("this is a whole song: pads take sounds up to {PAD_S} seconds. Load it on a deck instead."));
        }
        s.pad(pad, PadCmd::Load(Arc::new(Track::new(rate, sound, Grid::default()))))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn live_mixer(live: tauri::State<'_, Live>, action: MixerAction) -> Result<(), String> {
    session(&live)?.mixer(action)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeckNow {
    seconds: f64,
    tempo: f64,
    cue: f64,
    looping: Option<(f64, f64)>,
    level: f32,
    playing: bool,
    synced: bool,
    /// Share of the song already split into stems, 0 to 1, and whether the part playing now is.
    stems: f64,
    stems_here: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Now {
    decks: Vec<DeckNow>,
    desk: Desk,
    master: f32,
    automix: Option<crate::automix::AutoNow>,
    /// Whether each pad sounds.
    pads: Vec<bool>,
    late: u64,
    lost: bool,
    stem_error: Option<String>,
}

#[tauri::command]
pub fn live_state(live: tauri::State<'_, Live>) -> Result<Now, String> {
    let s = session(&live)?;
    let tracks = lock(&s.decks).clone();
    let stem_error = lock(&s.stem_error).clone();
    let automix = lock(&s.auto).now.clone();
    let mut c = lock(&s.control);
    c.tidy();
    let decks = tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let d = c.state(i);
            let ready = t.as_ref().map_or(0, |t| (0..t.blocks()).filter(|b| t.has_stems(*b)).count());
            DeckNow {
                seconds: d.seconds,
                tempo: d.tempo,
                cue: d.cue,
                looping: d.looping,
                level: d.level,
                playing: d.playing,
                synced: d.synced,
                stems: t.as_ref().map_or(0.0, |t| ready as f64 / t.blocks().max(1) as f64),
                stems_here: t.as_ref().is_some_and(|t| t.has_stems((d.seconds * t.rate as f64) as usize / BLOCK)),
            }
        })
        .collect();
    Ok(Now {
        decks,
        desk: s.desk(),
        master: c.master_level(),
        automix,
        pads: (0..PADS).map(|p| c.pads() & (1 << p) != 0).collect(),
        late: s.playing.as_ref().map_or(0, |p| p.health.late.load(Relaxed)),
        lost: s.playing.as_ref().is_some_and(|p| p.health.lost.load(Relaxed)),
        stem_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serato_markers_become_tempo_marks() {
        use serato::GridMarker::{Beats, Tempo};
        let m = marks_from_serato(&[Beats { position_s: 1.0, beats_to_next: 16 }, Tempo { position_s: 9.0, bpm: 125.0 }]);
        assert_eq!(pairs(&m), [(1.0, 120.0), (9.0, 125.0)]);
        assert!(marks_from_serato(&[Beats { position_s: 1.0, beats_to_next: 4 }]).is_empty(), "no tempo without a next marker");
    }

    #[test]
    fn the_part_that_plays_next_is_split_first() {
        let t = Track::new(100, vec![[0; 2]; BLOCK * 3], Grid::default());
        let done = |b| assert!(t.add_stems(b, vec![[[0; 2]; 3]; BLOCK].into()));
        let middle = BLOCK as f64 * 1.5 / 100.0;
        assert_eq!(next_block(&t, middle), Some((0, 1)));
        done(1);
        assert_eq!(next_block(&t, middle), Some((1, 2)));
        done(2);
        assert_eq!(next_block(&t, middle).map(|n| n.1), Some(0), "earlier parts come last");
        done(0);
        assert_eq!(next_block(&t, middle), None);
    }

    #[test]
    fn the_window_s_words_are_understood() {
        let read = |s: &str| serde_json::from_str::<DeckAction>(s).unwrap();
        assert_eq!(read(r#"{"do":"play"}"#), DeckAction::Play);
        assert_eq!(read(r#"{"do":"hotCue","value":12.5}"#), DeckAction::HotCue(12.5));
        assert_eq!(read(r#"{"do":"scratch","value":null}"#), DeckAction::Scratch(None));
    }

    #[test]
    fn the_wave_has_three_bytes_per_slice() {
        let bytes = base64::engine::general_purpose::STANDARD.decode(wave(&vec![[16_000; 2]; 44_100], 44_100)).unwrap();
        assert_eq!(bytes.len(), 150 * 3);
    }
}
