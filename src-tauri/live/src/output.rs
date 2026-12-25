//! Sends the engine's sound to a sound card: any one the system knows, or on Windows an ASIO driver,
//! which is how consoles show all their channels.
use crate::engine::{engine, Control, Engine, DECKS};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::time::Instant;

/// What one pair of output channels plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bus {
    Silent,
    Master,
    Phones,
    /// One deck before the mixer, for a console that mixes by itself.
    Deck(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// Give this to [`open`].
    pub id: String,
    pub name: String,
    /// Not known for ASIO drivers until they are opened.
    pub channels: Option<usize>,
}

/// Counters of the sound thread.
#[derive(Default)]
pub struct Health {
    /// Times the card asked for sound.
    pub calls: AtomicU64,
    /// Times it asked too late, or making the sound took too long: a possible dropout.
    pub late: AtomicU64,
    /// Slowest answer, as a share of the time available (1000 = all of it).
    pub load: AtomicU64,
    /// The card stopped, for example because it was unplugged.
    pub lost: AtomicBool,
}

/// The engine plus which bus goes to which channel.
pub struct Renderer {
    engine: Engine,
    buses: Vec<Bus>,
    channels: usize,
    rate: f64,
    last: Option<Instant>,
    health: Arc<Health>,
}

impl Renderer {
    /// Makes `frames` frames; `put` gets (frame, channel, sample).
    pub fn fill(&mut self, frames: usize, mut put: impl FnMut(usize, usize, f32)) {
        let start = Instant::now();
        let time = frames as f64 / self.rate;
        let mut late = self.last.is_some_and(|l| (start - l).as_secs_f64() > time * 2.0 + 0.005);
        self.last = Some(start);
        let (buses, channels) = (&self.buses, self.channels);
        self.engine.process(frames, |i, o| {
            for pair in 0..channels.div_ceil(2) {
                let x = match buses.get(pair) {
                    Some(Bus::Master) => o.master,
                    Some(Bus::Phones) => o.phones,
                    Some(Bus::Deck(d)) => o.decks[(*d).min(DECKS - 1)],
                    _ => [0.0; 2],
                };
                for (side, v) in x.into_iter().enumerate().take(channels - pair * 2) {
                    put(i, pair * 2 + side, v);
                }
            }
        });
        let share = start.elapsed().as_secs_f64() / time;
        late |= share > 1.0;
        self.health.calls.fetch_add(1, Relaxed);
        self.health.late.fetch_add(late as u64, Relaxed);
        self.health.load.fetch_max((share * 1000.0) as u64, Relaxed);
    }
}

fn name(d: &cpal::Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "Unknown sound card".into())
}

/// Every sound card, the system's default first.
pub fn cards() -> Vec<Card> {
    let host = cpal::default_host();
    let mut out: Vec<Card> = host
        .default_output_device()
        .map(|d| Card { id: String::new(), name: format!("System default ({})", name(&d)), channels: channels(&d) })
        .into_iter()
        .collect();
    for d in host.output_devices().into_iter().flatten() {
        let name = name(&d);
        out.push(Card { id: format!("system:{name}"), channels: channels(&d), name });
    }
    #[cfg(windows)]
    out.extend(crate::asio::drivers().into_iter().map(|(name, _)| Card { id: format!("asio:{name}"), name: format!("{name} (ASIO)"), channels: None }));
    out
}

fn channels(d: &cpal::Device) -> Option<usize> {
    d.default_output_config().ok().map(|c| c.channels() as usize)
}

/// An open sound card. Dropping it stops the sound.
pub struct Playing {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub health: Arc<Health>,
    pub rate: u32,
    pub channels: usize,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

type Ready = mpsc::Sender<Result<(Control, u32, usize), String>>;

/// Opens a card and starts the engine on it. `buses` says what each channel pair plays; pairs
/// the card does not have are left out.
pub fn open(id: &str, buses: Vec<Bus>) -> Result<(Control, Playing), String> {
    let health = Arc::new(Health::default());
    let (stop, wait) = mpsc::channel::<()>();
    let (ready, answer) = mpsc::channel();
    let (card, h) = (id.to_string(), health.clone());
    // Sound cards want to be opened, used and closed on one thread.
    let thread = std::thread::Builder::new()
        .name("sound card".into())
        .spawn(move || {
            let result = match card.strip_prefix("asio:") {
                Some(name) => run_asio(name, buses, h, &ready, &wait),
                None => run_system(card.strip_prefix("system:"), buses, h, &ready, &wait),
            };
            if let Err(e) = result {
                let _ = ready.send(Err(e));
            }
        })
        .map_err(|e| e.to_string())?;
    let (control, rate, channels) = answer.recv().map_err(|_| "the sound card did not answer")??;
    Ok((control, Playing { stop: Some(stop), thread: Some(thread), health, rate, channels }))
}

fn renderer(rate: u32, channels: usize, buses: Vec<Bus>, health: Arc<Health>) -> (Control, Renderer) {
    let (control, engine) = engine(rate);
    (control, Renderer { engine, buses, channels, rate: rate as f64, last: None, health })
}

fn run_system(wanted: Option<&str>, buses: Vec<Bus>, health: Arc<Health>, ready: &Ready, wait: &mpsc::Receiver<()>) -> Result<(), String> {
    let host = cpal::default_host();
    let device = match wanted {
        None => host.default_output_device().ok_or("this computer has no sound output")?,
        Some(w) => host.output_devices().map_err(|e| e.to_string())?.find(|d| name(d) == w).ok_or(format!("{w} is not connected"))?,
    };
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    if config.sample_format() != cpal::SampleFormat::F32 {
        return Err(format!("{} uses a sound format Tornamesa does not know: {}", name(&device), config.sample_format()));
    }
    let config: cpal::StreamConfig = config.into();
    let (rate, channels) = (config.sample_rate, config.channels as usize);
    let (control, mut r) = renderer(rate, channels, buses, health.clone());
    let fill = move |out: &mut [f32], _: &cpal::OutputCallbackInfo| r.fill(out.len() / channels, |f, c, v| out[f * channels + c] = v);
    let lost = move |e: cpal::Error| {
        if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated) {
            health.lost.store(true, Relaxed);
        }
    };
    let stream = device.build_output_stream(config, fill, lost, None).map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    let _ = ready.send(Ok((control, rate, channels)));
    let _ = wait.recv();
    Ok(())
}

#[cfg(windows)]
fn run_asio(name: &str, buses: Vec<Bus>, health: Arc<Health>, ready: &Ready, wait: &mpsc::Receiver<()>) -> Result<(), String> {
    let (_, class) = crate::asio::drivers().into_iter().find(|(n, _)| n == name).ok_or(format!("{name} is not installed"))?;
    let driver = crate::asio::Driver::open(&class)?;
    let (control, r) = renderer(driver.rate, driver.outputs, buses, health);
    let mut control = Some(control);
    driver.play(r, || {
        if let Some(c) = control.take() {
            let _ = ready.send(Ok((c, driver.rate, driver.outputs)));
        }
        let _ = wait.recv();
    })?;
    Ok(())
}

#[cfg(not(windows))]
fn run_asio(_: &str, _: Vec<Bus>, _: Arc<Health>, _: &Ready, _: &mpsc::Receiver<()>) -> Result<(), String> {
    Err("ASIO drivers exist only on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cmd, DeckCmd, Grid, Track};

    #[test]
    fn each_bus_reaches_its_own_channels() {
        let health = Arc::new(Health::default());
        let (mut c, mut r) = renderer(48_000, 5, vec![Bus::Deck(1), Bus::Silent, Bus::Master], health.clone());
        c.deck(1, DeckCmd::Load(Arc::new(Track::new(48_000, vec![[8_192, -8_192]; 48_000], Grid::default())), 0.0));
        c.deck(1, DeckCmd::Fader(0.0));
        c.deck(1, DeckCmd::Play);
        let mut out = vec![[9.0f32; 5]; 9_600];
        r.fill(9_600, |f, ch, v| out[f][ch] = v);
        let last = out[9_599];
        assert!((last[0] - 0.25).abs() < 1e-3 && (last[1] + 0.25).abs() < 1e-3, "the console mixes by itself: {last:?}");
        assert_eq!(last[2..], [0.0; 3]);
        assert_eq!(health.calls.load(Relaxed), 1);
    }

    /// Opt-in, because it uses this computer's sound card. Plays silence:
    /// `TORNAMESA_SOUND_TEST="" cargo test --release real_card -- --nocapture`.
    #[test]
    fn a_real_card_asks_for_sound_on_time() {
        let Ok(id) = std::env::var("TORNAMESA_SOUND_TEST") else { return };
        for c in cards() {
            println!("{c:?}");
        }
        let (mut c, p) = open(&id, vec![Bus::Master, Bus::Phones]).unwrap();
        c.send(Cmd::Master(0.0));
        c.deck(0, DeckCmd::Load(Arc::new(Track::new(44_100, vec![[1; 2]; 44_100 * 20], Grid::default())), 0.0));
        c.deck(0, DeckCmd::Play);
        std::thread::sleep(std::time::Duration::from_secs(8));
        let get = |a: &AtomicU64| a.load(Relaxed);
        println!("{} Hz, {} channels, {} calls, {} late, busiest {:.1}%", p.rate, p.channels, get(&p.health.calls), get(&p.health.late), get(&p.health.load) as f64 / 10.0);
        assert!((c.state(0).seconds - 8.0).abs() < 0.5, "played {} s", c.state(0).seconds);
    }
}
