//! Connects a DJ console: what its controls do, which ones have been learned, and its button lights.
//! Learned controls are kept per console in the app's own settings folder.
use crate::live::{lock, session, DeckAction, Live, MixerAction, Session};
use midir::{MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use tornamesa_live::console::{learn, light, Binding, Event, Jog, JogMove, Kind, Message, Need, Reader};

/// Decks a console can be taught. The screen shows two.
const DECKS: usize = 2;

/// Functions of a deck, in the order the step-by-step teaching asks for them. `src/live.ts` has their names.
const DECK_JOBS: [(&str, Need); 37] = [
    ("play", Need::Button),
    ("cue", Need::Button),
    ("sync", Need::Button),
    ("jogTouch", Need::Button),
    ("jog", Need::Wheel),
    // The rim, or the wheel when the top is not touched: many consoles send something else for it.
    ("jogSide", Need::Wheel),
    ("tempo", Need::Slider),
    ("load", Need::Button),
    ("fader", Need::Slider),
    ("trim", Need::Slider),
    ("high", Need::Slider),
    ("mid", Need::Slider),
    ("low", Need::Slider),
    ("filter", Need::Slider),
    ("headphones", Need::Button),
    ("hotCue1", Need::Button),
    ("hotCue2", Need::Button),
    ("hotCue3", Need::Button),
    ("hotCue4", Need::Button),
    ("hotCue5", Need::Button),
    ("hotCue6", Need::Button),
    ("hotCue7", Need::Button),
    ("hotCue8", Need::Button),
    ("vocals", Need::Button),
    ("drums", Need::Button),
    ("bass", Need::Button),
    ("other", Need::Button),
    ("loop1", Need::Button),
    ("loop2", Need::Button),
    ("loop4", Need::Button),
    ("loop8", Need::Button),
    ("loop16", Need::Button),
    ("loopHalf", Need::Button),
    ("loopDouble", Need::Button),
    ("loopOff", Need::Button),
    ("keyLock", Need::Button),
    ("quantize", Need::Button),
];
const DESK_JOBS: [(&str, Need); 14] = [
    ("browse", Need::Wheel), ("crossfader", Need::Slider), ("master", Need::Slider), ("phonesVolume", Need::Slider), ("phonesMix", Need::Slider),
    ("sampler", Need::Slider),
    ("pad1", Need::Button),
    ("pad2", Need::Button),
    ("pad3", Need::Button),
    ("pad4", Need::Button),
    ("pad5", Need::Button),
    ("pad6", Need::Button),
    ("pad7", Need::Button),
    ("pad8", Need::Button),
];

/// "1.play" is play on the second deck; "crossfader" belongs to no deck.
fn job(id: &str) -> Option<(Option<usize>, &'static str, Need)> {
    if let Some((deck, name)) = id.split_once('.') {
        let deck = deck.parse().ok().filter(|d| *d < DECKS)?;
        return DECK_JOBS.iter().find(|j| j.0 == name).map(|j| (Some(deck), j.0, j.1));
    }
    DESK_JOBS.iter().find(|j| j.0 == id).map(|j| (None, j.0, j.1))
}

type Bindings = Vec<(String, Binding)>;

#[derive(Default)]
struct Inner {
    name: String,
    file: PathBuf,
    bindings: Bindings,
    /// Everything heard since teaching started, and when the last message came.
    teaching: Option<(String, Vec<Message>, Instant)>,
    heard: u64,
}

struct Open {
    /// Kept only to stay connected.
    _input: MidiInputConnection<()>,
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
pub struct Console(Mutex<Option<Open>>);

const KINDS: [(Kind, &str); 6] = [
    (Kind::Button, "button"),
    (Kind::Slider, "slider"),
    (Kind::FineSlider, "fineSlider"),
    (Kind::Bend, "bend"),
    (Kind::WheelMiddle, "wheelMiddle"),
    (Kind::WheelZero, "wheelZero"),
];

fn to_file(name: &str, bindings: &Bindings) -> serde_json::Value {
    let controls: serde_json::Map<_, _> = bindings
        .iter()
        .map(|(id, b)| {
            let kind = KINDS.iter().find(|k| k.0 == b.kind).map_or("", |k| k.1);
            (id.clone(), json!({ "status": b.status, "data": b.data, "kind": kind, "reversed": b.reversed, "steps": b.steps }))
        })
        .collect();
    json!({ "console": name, "controls": controls })
}

/// Entries this version does not know are left out.
fn from_file(text: &str) -> Bindings {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let Some(controls) = v["controls"].as_object() else { return vec![] };
    let byte = |v: &serde_json::Value| v.as_u64().and_then(|n| u8::try_from(n).ok());
    controls
        .iter()
        .filter_map(|(id, c)| {
            job(id)?;
            let kind = KINDS.iter().find(|k| Some(k.1) == c["kind"].as_str())?.0;
            let b = Binding { status: byte(&c["status"])?, data: byte(&c["data"])?, kind, reversed: c["reversed"].as_bool()?, steps: c["steps"].as_u64()? as u32 };
            Some((id.clone(), b))
        })
        .collect()
}

fn save(inner: &Inner) -> Result<(), String> {
    if let Some(folder) = inner.file.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    std::fs::write(&inner.file, serde_json::to_string_pretty(&to_file(&inner.name, &inner.bindings)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Consoles and other MIDI devices connected now.
#[tauri::command]
pub async fn console_ports() -> Result<Vec<String>, String> {
    let input = MidiInput::new("Tornamesa").map_err(|e| e.to_string())?;
    Ok(input.ports().iter().filter_map(|p| input.port_name(p).ok()).collect())
}

/// Connects a console by name; an empty name disconnects.
#[tauri::command]
pub async fn console_open(app: tauri::AppHandle, console: tauri::State<'_, Console>, name: String) -> Result<(), String> {
    drop(lock(&console.0).take());
    if name.is_empty() {
        return Ok(());
    }
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let file = app.path().app_config_dir().map_err(|e| e.to_string())?.join("consoles").join(format!("{safe}.json"));
    let bindings = std::fs::read_to_string(&file).map(|t| from_file(&t)).unwrap_or_default();
    let inner = Arc::new(Mutex::new(Inner { name: name.clone(), file, bindings, ..Default::default() }));
    let (send, receive) = channel::<Message>();
    let input = MidiInput::new("Tornamesa").map_err(|e| e.to_string())?;
    let port = input.ports().into_iter().find(|p| input.port_name(p).is_ok_and(|n| n == name)).ok_or(format!("{name} is not connected"))?;
    let input = input.connect(&port, "in", listener(send), ()).map_err(|e| format!("{name}: {e}. Close other DJ programs and try again."))?;
    // Lights are a bonus: a console without them still works.
    let output = MidiOutput::new("Tornamesa").ok().and_then(|o| {
        let same = |n: &str| n == name || n.trim_end_matches(char::is_numeric) == name.trim_end_matches(char::is_numeric);
        let port = o.ports().into_iter().find(|p| o.port_name(p).is_ok_and(|n| same(&n)))?;
        o.connect(&port, "out").ok()
    });
    let shared = inner.clone();
    std::thread::Builder::new().name("console".into()).spawn(move || work(&app, &shared, &receive, output)).map_err(|e| e.to_string())?;
    *lock(&console.0) = Some(Open { _input: input, inner });
    Ok(())
}

fn listener(send: Sender<Message>) -> impl FnMut(u64, &[u8], &mut ()) + Send {
    move |_, m, _| {
        // Clock ticks and long system messages are not controls.
        if let [s, d, v] = *m {
            if s < 0xF0 {
                let _ = send.send([s, d, v]);
            }
        }
    }
}

/// Handles what the console sends until it is disconnected.
fn work(app: &tauri::AppHandle, inner: &Mutex<Inner>, receive: &std::sync::mpsc::Receiver<Message>, mut output: Option<MidiOutputConnection>) {
    let start = Instant::now();
    let mut reader = Reader::default();
    let mut jogs = [Jog::default(); DECKS];
    let mut lit: HashMap<Message, ()> = HashMap::new();
    let mut looked = Instant::now();
    loop {
        let message = match receive.recv_timeout(Duration::from_millis(15)) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let now = start.elapsed().as_secs_f64();
        let live = app.state::<Live>();
        let s = session(&live).ok();
        if let Some(m) = message {
            let events: Vec<(String, Event, u32)> = {
                let mut i = lock(inner);
                i.heard += 1;
                if let Some((_, heard, last)) = &mut i.teaching {
                    heard.push(m);
                    *last = Instant::now();
                    continue;
                }
                i.bindings.iter().filter_map(|(id, b)| reader.read(b, m).map(|e| (id.clone(), e, b.steps))).collect()
            };
            for (id, event, steps) in events {
                act(app, s.as_deref(), &mut jogs, &id, event, steps, now);
            }
        }
        if let Some(s) = &s {
            for (deck, jog) in jogs.iter_mut().enumerate() {
                if let Some(m) = jog.rest(now) {
                    let _ = s.deck(deck, jog_action(m));
                }
            }
        }
        if let (Some(o), true) = (&mut output, looked.elapsed() > Duration::from_millis(40)) {
            looked = Instant::now();
            let bindings = lock(inner).bindings.clone();
            for (id, b) in &bindings {
                let Some(want) = lit_now(s.as_deref(), id).and_then(|on| light(b, on)) else { continue };
                if !lit.contains_key(&want) {
                    lit.retain(|m, _| m[..2] != want[..2]);
                    lit.insert(want, ());
                    let _ = o.send(&want);
                }
            }
        }
    }
}

fn jog_action(m: JogMove) -> DeckAction {
    match m {
        JogMove::Scratch(v) => DeckAction::Scratch(v),
        JogMove::Bend(v) => DeckAction::Bend(v),
    }
}

/// Whether a button's light should be on; `None` for controls without one.
fn lit_now(s: Option<&Session>, id: &str) -> Option<bool> {
    let (Some(deck), name, Need::Button) = job(id)? else { return None };
    let Some(s) = s else { return Some(false) };
    let (playing, synced, looping) = s.running(deck);
    if let Some(n) = name.strip_prefix("hotCue") {
        return Some(s.hot_cue(deck, n.parse::<u8>().ok()? - 1).is_some());
    }
    Some(match name {
        "play" => playing,
        "cue" => !playing,
        "sync" => synced,
        "loopOff" => looping,
        "jogTouch" | "load" => return None,
        _ => on(s, deck, name)?,
    })
}

/// How a switch stands on the desk.
fn on(s: &Session, deck: usize, name: &str) -> Option<bool> {
    let desk = serde_json::to_value(s.desk().decks[deck]).ok()?;
    desk[name].as_bool().or_else(|| desk[name].as_f64().map(|v| v > 0.5))
}

/// The action a press or a slider means, written like the ones the window sends.
fn action(s: &Session, deck: usize, name: &str, event: Event) -> Option<serde_json::Value> {
    let (playing, synced, _) = s.running(deck);
    Some(match event {
        Event::Press(down) => match name {
            "cue" => json!({ "do": if down { "cueDown" } else { "cueUp" } }),
            _ if !down => return None,
            "play" => json!({ "do": if playing { "pause" } else { "play" } }),
            "sync" => json!({ "do": "sync", "value": !synced }),
            "loopHalf" => json!({ "do": "loopScale", "value": 0.5 }),
            "loopDouble" => json!({ "do": "loopScale", "value": 2.0 }),
            "loopOff" => json!({ "do": "loopOff" }),
            "vocals" | "drums" | "bass" | "other" => json!({ "do": name, "value": if on(s, deck, name)? { 0.0 } else { 1.0 } }),
            "headphones" | "keyLock" | "quantize" => json!({ "do": name, "value": !on(s, deck, name)? }),
            _ => {
                if let Some(n) = name.strip_prefix("hotCue") {
                    json!({ "do": "hotCue", "value": s.hot_cue(deck, n.parse::<u8>().ok()? - 1)? })
                } else {
                    json!({ "do": "loopBeats", "value": name.strip_prefix("loop")?.parse::<f64>().ok()? })
                }
            }
        },
        Event::Value(v) => match name {
            "tempo" => json!({ "do": "tempo", "value": 1.0 + (v as f64 * 2.0 - 1.0) * s.desk().decks[deck].range / 100.0 }),
            "fader" => json!({ "do": "fader", "value": v }),
            // Knobs have their middle at 0; a console rarely hits it exactly.
            _ => json!({ "do": name, "value": if (v - 0.5).abs() < 0.012 { 0.0 } else { v * 2.0 - 1.0 } }),
        },
        Event::Steps(_) => return None,
    })
}

fn act(app: &tauri::AppHandle, s: Option<&Session>, jogs: &mut [Jog; DECKS], id: &str, event: Event, steps: u32, now: f64) {
    let Some((deck, name, _)) = job(id) else { return };
    // Browsing and loading happen in the window, which knows the song list. They work without sound.
    match (name, event) {
        ("browse", Event::Steps(by)) => return drop(app.emit("console-browse", by)),
        ("load", Event::Press(true)) => return drop(app.emit("console-load", deck)),
        ("load", _) => return,
        _ => {}
    }
    let Some(s) = s else { return };
    // A refused command means the sound card is gone, which the window already shows.
    let Some(deck) = deck else {
        if let (Some(n), Event::Press(true)) = (name.strip_prefix("pad").and_then(|n| n.parse::<usize>().ok()), event) {
            let _ = s.hit(n - 1);
        }
        if let Event::Value(v) = event {
            let v = if name == "crossfader" { v * 2.0 - 1.0 } else { v };
            if let Ok(a) = serde_json::from_value::<MixerAction>(json!({ "do": name, "value": v })) {
                let _ = s.mixer(a);
            }
        }
        return;
    };
    let a = match (name, event) {
        ("jogTouch", Event::Press(down)) => Some(jog_action(jogs[deck].touch(down, now))),
        ("jog" | "jogSide", Event::Steps(n)) => Some(jog_action(jogs[deck].turn(n, steps, now))),
        _ => action(s, deck, name, event).and_then(|a| serde_json::from_value(a).ok()),
    };
    if let Some(a) = a {
        let _ = s.deck(deck, a);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleNow {
    name: String,
    /// Controls that have been taught, by function.
    known: Vec<String>,
    /// Messages received so far: shows whether the console says anything at all.
    heard: u64,
}

#[tauri::command]
pub fn console_state(console: tauri::State<'_, Console>) -> Option<ConsoleNow> {
    lock(&console.0).as_ref().map(|o| {
        let i = lock(&o.inner);
        ConsoleNow { name: i.name.clone(), known: i.bindings.iter().map(|b| b.0.clone()).collect(), heard: i.heard }
    })
}

/// Starts listening for the control of one function; an empty id stops.
#[tauri::command]
pub fn console_learn(console: tauri::State<'_, Console>, id: String) -> Result<(), String> {
    let open = lock(&console.0);
    let mut i = lock(&open.as_ref().ok_or("connect a console first")?.inner);
    if !id.is_empty() && job(&id).is_none() {
        return Err(format!("unknown function {id}"));
    }
    i.teaching = (!id.is_empty()).then(|| (id, vec![], Instant::now()));
    Ok(())
}

/// How long a control has to be quiet before it counts as done: a slow slider pauses on its way.
fn quiet(need: Need) -> Duration {
    Duration::from_millis(if need == Need::Button { 150 } else { 1200 })
}

/// Whether the control being taught has been found: "waiting", "moving" or "learned".
#[tauri::command]
pub fn console_heard(console: tauri::State<'_, Console>) -> Result<&'static str, String> {
    let open = lock(&console.0);
    let mut i = lock(&open.as_ref().ok_or("the console was disconnected")?.inner);
    let Some((id, heard, last)) = &i.teaching else { return Ok("waiting") };
    let (_, _, need) = job(id).ok_or("unknown function")?;
    if heard.is_empty() {
        return Ok("waiting");
    }
    if last.elapsed() < quiet(need) {
        return Ok("moving");
    }
    let (id, found) = (id.clone(), learn(need, heard));
    let Some(b) = found else {
        // Something else was touched: listen again.
        i.teaching = Some((id, vec![], Instant::now()));
        return Ok("waiting");
    };
    i.teaching = None;
    // One control does one thing.
    i.bindings.retain(|(k, old)| *k != id && (old.status, old.data) != (b.status, b.data));
    i.bindings.push((id, b));
    save(&i)?;
    Ok("learned")
}

#[tauri::command]
pub fn console_forget(console: tauri::State<'_, Console>, id: String) -> Result<(), String> {
    let open = lock(&console.0);
    let mut i = lock(&open.as_ref().ok_or("connect a console first")?.inner);
    i.bindings.retain(|b| b.0 != id);
    save(&i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learned_controls_survive_being_saved() {
        let b = Binding { status: 0xB1, data: 19, kind: Kind::FineSlider, reversed: true, steps: 0 };
        let all = vec![("1.fader".to_string(), b), ("browse".to_string(), Binding { kind: Kind::WheelZero, steps: 24, ..b })];
        let mut back = from_file(&to_file("XDJ", &all).to_string());
        back.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(back, all);
        assert!(from_file("{ broken").is_empty());
        assert!(from_file(r#"{"controls":{"9.play":{"status":144,"data":1,"kind":"button","reversed":false,"steps":0}}}"#).is_empty());
    }

    #[test]
    fn functions_are_found_by_name() {
        assert_eq!(job("1.play"), Some((Some(1), "play", Need::Button)));
        assert_eq!(job("crossfader"), Some((None, "crossfader", Need::Slider)));
        assert_eq!((job("play"), job("2.play"), job("0.browse")), (None, None, None));
    }

    /// Every function must turn into something the engine understands.
    #[test]
    fn every_function_does_something() {
        let s = Session::silent();
        for (name, need) in DECK_JOBS {
            if matches!(name, "jog" | "jogSide" | "jogTouch" | "load") || name.starts_with("hotCue") {
                continue;
            }
            let event = if need == Need::Button { Event::Press(true) } else { Event::Value(0.25) };
            let a = action(&s, 0, name, event).unwrap_or_else(|| panic!("{name} does nothing"));
            let read: Result<DeckAction, _> = serde_json::from_value(a);
            s.deck(0, read.unwrap_or_else(|e| panic!("{name}: {e}"))).unwrap();
        }
        let desk = s.desk().decks[0];
        assert_eq!(on(&s, 0, "vocals"), Some(false), "a press turned it off");
        assert_eq!((on(&s, 0, "keyLock"), on(&s, 0, "headphones")), (Some(false), Some(true)));
        assert_eq!(serde_json::to_value(desk).unwrap()["low"], -0.5);
        assert_eq!((lit_now(Some(&s), "0.vocals"), lit_now(Some(&s), "0.play"), lit_now(Some(&s), "crossfader")), (Some(false), Some(false), None));
        for (name, need) in DESK_JOBS {
            assert!(need != Need::Slider || serde_json::from_value::<MixerAction>(json!({ "do": name, "value": 0.5 })).is_ok(), "{name}");
        }
    }
}
