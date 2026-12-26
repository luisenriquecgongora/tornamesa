//! Step 0 of Tornamesa Live (JEF-6403D519): find out what a DJ console sends to a computer and
//! which audio channels it offers. It listens and plays sound; it sends nothing to the console's
//! controls and writes only its own report.
#[cfg(windows)]
mod asio;
mod sound;
mod summary;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sound::{Player, Source};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use summary::{describe, Event};

/// Pioneer and AlphaTheta USB vendor numbers.
const VENDORS: [u16; 2] = [0x08e4, 0x2b73];

const CONTROLS: [&str; 26] = [
    "Deck 1: press PLAY/PAUSE",
    "Deck 1: press CUE",
    "Deck 1: touch the TOP of the jog wheel without turning it",
    "Deck 1: turn the jog wheel by its top, slowly, both ways",
    "Deck 1: turn the jog wheel by its outer edge, both ways",
    "Deck 1: move the TEMPO slider from end to end",
    "Deck 1: press each of the 8 pads once",
    "Deck 1: press the HOT CUE, BEAT LOOP, SLIP LOOP and BEAT JUMP pad mode buttons",
    "Deck 1: press LOOP IN, LOOP OUT and RELOOP",
    "Deck 1: press SYNC and MASTER",
    "Deck 2: press PLAY/PAUSE",
    "Deck 2: press CUE",
    "Deck 2: turn the jog wheel by its top, slowly, both ways",
    "Deck 2: move the TEMPO slider from end to end",
    "Deck 2: press each of the 8 pads once",
    "Browse: turn the rotary selector, then press it",
    "Browse: press LOAD 1, then LOAD 2",
    "Mixer channel 1: move the fader from end to end",
    "Mixer channel 1: turn TRIM",
    "Mixer channel 1: turn EQ HI, then MID, then LOW",
    "Mixer channel 1: turn the COLOR knob",
    "Mixer channel 1: press the headphone CUE button",
    "Mixer channel 2: move the fader from end to end",
    "Mixer: move the crossfader from end to end",
    "Mixer: turn the headphone MIXING and LEVEL knobs",
    "Effects: press BEAT FX ON/OFF and turn its LEVEL/DEPTH knob",
];

/// The report so far, and the file it is saved in: a new one per run, so no result is overwritten.
struct Report(String, PathBuf);
impl Report {
    fn line(&mut self, s: impl AsRef<str>) {
        println!("{}", s.as_ref());
        let _ = writeln!(self.0, "{}", s.as_ref());
        // Saved as we go, so a crash or an unplugged cable loses nothing.
        if let Err(e) = std::fs::write(&self.1, &self.0) {
            eprintln!("could not save {}: {e}", self.1.display());
        }
    }
}

/// One line typed by the user; `None` when input is closed.
fn ask(prompt: &str) -> Option<String> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    match std::io::stdin().read_line(&mut s) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(s.trim().to_string()),
    }
}

fn is_console(name: &str) -> bool {
    let n = name.to_lowercase();
    ["xdj", "ddj", "cdj", "djm", "pioneer", "alphatheta"].iter().any(|k| n.contains(k))
}

fn list(r: &mut Report) {
    r.line("\n== MIDI inputs ==");
    match midir::MidiInput::new("xdj-probe") {
        Ok(m) => {
            let ports = m.ports();
            if ports.is_empty() {
                r.line("  none");
            }
            for (i, p) in ports.iter().enumerate() {
                r.line(format!("  port {i}: {}", m.port_name(p).unwrap_or_default()));
            }
        }
        Err(e) => r.line(format!("  error: {e}")),
    }
    r.line("\n== HID devices (Pioneer / AlphaTheta) ==");
    match hidapi::HidApi::new() {
        Ok(api) => {
            let mut any = false;
            for d in api.device_list().filter(|d| VENDORS.contains(&d.vendor_id())) {
                any = true;
                let name = d.product_string().unwrap_or("?");
                r.line(format!("  {:04x}:{:04x} {name} usage {:04x}/{:04x} interface {}", d.vendor_id(), d.product_id(), d.usage_page(), d.usage(), d.interface_number()));
            }
            if !any {
                r.line("  none");
            }
        }
        Err(e) => r.line(format!("  error: {e}")),
    }
    r.line("\n== Windows / Mac audio outputs ==");
    match cpal::default_host().output_devices() {
        Ok(devices) => {
            for d in devices {
                let most = d.supported_output_configs().map(|c| c.map(|c| c.channels()).max().unwrap_or(0)).unwrap_or(0);
                r.line(format!("  {} | up to {most} channels", device_name(&d)));
            }
        }
        Err(e) => r.line(format!("  error: {e}")),
    }
    #[cfg(windows)]
    {
        r.line("\n== ASIO drivers installed ==");
        for (name, _) in asio::drivers() {
            r.line(format!("  {name}"));
        }
    }
}

fn device_name(d: &cpal::Device) -> String {
    d.description().map(|x| x.to_string()).unwrap_or_else(|_| "unknown".into())
}

fn take(events: &Mutex<Vec<Event>>) -> Vec<Event> {
    std::mem::take(&mut *events.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Asks for each control in turn and records what arrives while it is used.
fn controls(r: &mut Report) -> Result<(), String> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let mut connections = Vec::new();
    let lister = midir::MidiInput::new("xdj-probe").map_err(|e| e.to_string())?;
    for (i, port) in lister.ports().iter().enumerate() {
        let name = lister.port_name(port).unwrap_or_default();
        if !is_console(&name) {
            continue;
        }
        let mut input = midir::MidiInput::new("xdj-probe").map_err(|e| e.to_string())?;
        input.ignore(midir::Ignore::TimeAndActiveSense);
        let sink = events.clone();
        let listen = move |_t: u64, bytes: &[u8], _: &mut ()| {
            sink.lock().unwrap_or_else(|e| e.into_inner()).push(Event::Midi { port: i, bytes: bytes.to_vec() });
        };
        match input.connect(port, "xdj-probe", listen, ()) {
            Ok(c) => {
                r.line(format!("listening to MIDI port {i}: {name}"));
                connections.push(c);
            }
            Err(e) => r.line(format!("could not open MIDI port {i} {name}: {e} (close Serato and rekordbox)")),
        }
    }
    let mut hid = 0;
    if let Ok(api) = hidapi::HidApi::new() {
        for (i, info) in api.device_list().filter(|d| VENDORS.contains(&d.vendor_id())).enumerate() {
            match info.open_device(&api) {
                Ok(device) => {
                    hid += 1;
                    r.line(format!("listening to HID device {i}: {}", info.product_string().unwrap_or("?")));
                    let sink = events.clone();
                    std::thread::spawn(move || {
                        let mut buf = [0u8; 1024];
                        while let Ok(n) = device.read_timeout(&mut buf, 200) {
                            if n > 0 {
                                sink.lock().unwrap_or_else(|e| e.into_inner()).push(Event::Hid { device: i, bytes: buf[..n].to_vec() });
                            }
                        }
                    });
                }
                Err(e) => r.line(format!("could not open HID device {i}: {e}")),
            }
        }
    }
    if connections.is_empty() && hid == 0 {
        return Err("no Pioneer console found: connect it by USB, turn it on, and close Serato and rekordbox".into());
    }
    println!("\nOn the XDJ-XZ press LINK, then LOAD 1 and LOAD 2, so both decks control the computer.");
    if ask("Then take your hands off the console and press Enter: ").is_none() {
        return Ok(());
    }
    take(&events);
    println!("Listening to the untouched console for 3 seconds...");
    std::thread::sleep(Duration::from_secs(3));
    let idle = take(&events);
    r.line(format!("\nuntouched: {} messages in 3 s", idle.len()));
    println!("\nFor each control: use it, then press Enter. Type s to skip, q to stop.");
    for c in CONTROLS {
        take(&events);
        match ask(&format!("\n> {c}: ")).as_deref() {
            None | Some("q") => break,
            Some("s") => {
                r.line(format!("{c}\n    skipped"));
                continue;
            }
            Some(_) => {}
        }
        r.line(c);
        let found = describe(&idle, &take(&events));
        if found.is_empty() {
            r.line("    NOTHING RECEIVED");
        }
        found.iter().for_each(|l| r.line(format!("    {l}")));
    }
    Ok(())
}

/// An open audio output, whichever system it comes from.
enum Output {
    #[cfg(windows)]
    Asio(asio::Driver),
    System(cpal::Device, cpal::StreamConfig),
}

impl Output {
    fn rate(&self) -> u32 {
        match self {
            #[cfg(windows)]
            Output::Asio(d) => d.rate,
            Output::System(_, c) => c.sample_rate,
        }
    }

    fn pairs(&self) -> usize {
        match self {
            #[cfg(windows)]
            Output::Asio(d) => d.outputs / 2,
            Output::System(_, c) => c.channels as usize / 2,
        }
    }

    fn play(&self, source: Source, wait: impl FnOnce()) -> Result<(), String> {
        let mut player = Player::new(source, self.rate());
        sound::reset_counters();
        match self {
            #[cfg(windows)]
            Output::Asio(d) => d.play(player, wait).map(|_| ()),
            Output::System(d, c) => {
                let channels = c.channels as usize;
                let fill = move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                    let frames = out.len() / channels;
                    player.tick(frames);
                    for (i, frame) in out.chunks_exact_mut(channels).enumerate() {
                        frame.iter_mut().enumerate().for_each(|(ch, s)| *s = player.sample(i, ch));
                    }
                    player.advance(frames);
                };
                let stream = d.build_output_stream(c.clone(), fill, |e| eprintln!("audio: {e}"), None).map_err(|e| e.to_string())?;
                stream.play().map_err(|e| e.to_string())?;
                wait();
                Ok(())
            }
        }
    }
}

/// The console's ASIO driver when there is one, otherwise its normal audio output.
fn open_output(r: &mut Report, wanted: Option<&str>) -> Result<Output, String> {
    let matches = |name: &str| match wanted {
        Some(w) => name.to_lowercase().contains(&w.to_lowercase()),
        None => is_console(name),
    };
    #[cfg(windows)]
    for (name, id) in asio::drivers().into_iter().filter(|(n, _)| matches(n)) {
        match asio::Driver::open(&id) {
            Ok(d) => {
                r.line(format!("ASIO {name}: {} inputs, {} outputs, {} Hz, buffer {} samples ({:.1} ms)", d.inputs, d.outputs, d.rate, d.frames, d.frames as f64 * 1000.0 / d.rate as f64));
                r.line(format!("  outputs: {}", d.channel_names(false).join(", ")));
                r.line(format!("  inputs: {}", d.channel_names(true).join(", ")));
                if d.outputs >= 2 {
                    return Ok(Output::Asio(d));
                }
            }
            Err(e) => r.line(format!("ASIO {name}: {e}")),
        }
    }
    for d in cpal::default_host().output_devices().map_err(|e| e.to_string())? {
        let name = device_name(&d);
        if !matches(&name) {
            continue;
        }
        let config = d.default_output_config().map_err(|e| e.to_string())?;
        r.line(format!("{name}: {config:?}"));
        if config.sample_format() == cpal::SampleFormat::F32 && config.channels() >= 2 {
            return Ok(Output::System(d, config.into()));
        }
    }
    Err("no console audio output found: connect it by USB, turn it on, and install its driver".into())
}

/// How the last playback went: zero callbacks means the driver never asked for sound.
fn counters() -> String {
    use std::sync::atomic::Ordering::Relaxed;
    let ms = sound::WORST_US.load(Relaxed) as f64 / 1000.0;
    format!("audio callbacks: {}, late: {}, longest gap: {ms:.1} ms", sound::CALLBACKS.load(Relaxed), sound::LATE.load(Relaxed))
}

fn sound_test(r: &mut Report, wanted: Option<&str>, songs: &[PathBuf]) -> Result<(), String> {
    r.line("\n== Sound ==");
    let out = open_output(r, wanted)?;
    println!("\nTURN THE MASTER VOLUME DOWN before you start. Set mixer channels 1 and 2 to USB input.");
    if ask("Press Enter when ready, or q to stop: ").is_none_or(|a| a == "q") {
        return Ok(());
    }
    for pair in 0..out.pairs() {
        println!("\nBeeping on USB outputs {} and {}...", pair * 2 + 1, pair * 2 + 2);
        let mut heard = None;
        out.play(Source::Beep { pair }, || heard = ask("Which mixer channel shows it (1, 2, master, none)? "))?;
        r.line(format!("USB outputs {}/{}: heard on: {}", pair * 2 + 1, pair * 2 + 2, heard.unwrap_or_else(|| "no answer".into())));
        r.line(format!("  {}", counters()));
    }
    if songs.len() < 2 {
        println!("\nTo hear two songs at once: xdj-probe --sound song1.mp3 song2.mp3");
        return Ok(());
    }
    if out.pairs() < 2 {
        r.line("Only one stereo output: two decks cannot reach separate mixer channels this way.");
        return Ok(());
    }
    println!("\nLoading the first minute of two songs...");
    let loaded = songs[..2].iter().map(|p| sound::load(p, out.rate())).collect::<Result<Vec<_>, _>>()?;
    let mut heard = None;
    out.play(Source::Songs(loaded), || heard = ask("Each song should be on its own mixer channel. Move the faders, EQ and crossfader. Does each one affect only its song (yes/no)? "))?;
    r.line(format!("two songs on separate channels: {}", heard.unwrap_or_else(|| "no answer".into())));
    r.line(format!("  {}", counters()));
    Ok(())
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |f: &str| args.iter().position(|a| a == f).map(|i| args.remove(i)).is_some();
    let (only_list, only_controls, only_sound, help) = (flag("--list"), flag("--controls"), flag("--sound"), flag("--help"));
    let device = args.iter().position(|a| a == "--device").and_then(|i| {
        args.remove(i);
        (i < args.len()).then(|| args.remove(i))
    });
    if help || args.iter().any(|a| a.starts_with('-')) {
        println!("xdj-probe [song1 song2]            everything, step by step\nxdj-probe --list                   only what is connected\nxdj-probe --controls               only buttons, jogs and faders\nxdj-probe --sound [song1 song2]    only the audio channels\n  --device <name>                  use another audio device");
        return;
    }
    let songs: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
    let all = !(only_list || only_controls || only_sound);
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let file = std::env::current_dir().unwrap_or_default().join(format!("xdj-probe-{seconds}.txt"));
    let mut r = Report(String::new(), file);
    r.line(format!("xdj-probe {} on {}", env!("CARGO_PKG_VERSION"), std::env::consts::OS));
    list(&mut r);
    if all || only_controls {
        r.line("\n== Controls ==");
        if let Err(e) = controls(&mut r) {
            r.line(format!("controls: {e}"));
        }
    }
    if all || only_sound {
        if let Err(e) = sound_test(&mut r, device.as_deref(), &songs) {
            r.line(format!("sound: {e}"));
        }
    }
    println!("\nReport saved: {}", r.1.display());
}
