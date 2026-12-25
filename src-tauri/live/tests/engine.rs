//! Plays whole scenes through the engine without a sound card and checks what comes out.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use tornamesa_live::*;

const RATE: u32 = 48_000;

/// Counts memory requests made while the sound thread is working: there must be none.
struct Counting;
thread_local! { static WATCH: Cell<bool> = const { Cell::new(false) }; static COUNT: Cell<usize> = const { Cell::new(0) }; }
fn count() {
    if WATCH.with(Cell::get) {
        COUNT.with(|c| c.set(c.get() + 1));
    }
}
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        count();
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count();
        System.dealloc(p, l)
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

fn run(e: &mut Engine, seconds: f64) -> Vec<Output> {
    let n = (seconds * RATE as f64) as usize;
    let mut out = vec![Output::default(); n];
    COUNT.with(|c| c.set(0));
    WATCH.with(|w| w.set(true));
    e.process(n, |i, o| out[i] = *o);
    WATCH.with(|w| w.set(false));
    assert_eq!(COUNT.with(Cell::get), 0, "the sound thread asked for or freed memory");
    out
}

fn tone(rate: u32, seconds: f64, hz: f64) -> Vec<[i16; 2]> {
    (0..(seconds * rate as f64) as usize).map(|i| [((i as f64 * hz * std::f64::consts::TAU / rate as f64).sin() * 10_000.0) as i16; 2]).collect()
}

/// A click on every beat.
fn clicks(rate: u32, seconds: f64, first: f64, bpm: f64) -> Arc<Track> {
    let mut sound = vec![[0i16; 2]; (seconds * rate as f64) as usize];
    let mut at = first;
    while at < seconds - 0.1 {
        let i = (at * rate as f64).round() as usize;
        for (k, f) in sound[i..i + 60].iter_mut().enumerate() {
            *f = [((60 - k) * 400) as i16; 2];
        }
        at += 60.0 / bpm;
    }
    Arc::new(Track::new(rate, sound, Grid::steady(first, bpm)))
}

/// Times where a deck's clicks start, in seconds.
fn hits(out: &[Output], deck: usize) -> Vec<f64> {
    let mut found: Vec<f64> = vec![];
    for (i, o) in out.iter().enumerate() {
        let t = i as f64 / RATE as f64;
        if o.decks[deck][0] > 0.3 && found.last().is_none_or(|l| t - l > 0.1) {
            found.push(t);
        }
    }
    found
}

fn hz(out: &[Output]) -> f64 {
    let up = |w: &[Output]| w[0].decks[0][0] <= 0.0 && w[1].decks[0][0] > 0.0;
    let at: Vec<usize> = out.windows(2).enumerate().filter(|(_, w)| up(w)).map(|(i, _)| i).collect();
    (at.len() - 1) as f64 * RATE as f64 / (at[at.len() - 1] - at[0]) as f64
}

/// The biggest jump between neighbouring samples: a click would show up here.
fn roughest(out: &[Output]) -> f32 {
    out.windows(2).map(|w| (w[1].decks[0][0] - w[0].decks[0][0]).abs()).fold(0.0, f32::max)
}

#[test]
fn a_song_plays_at_its_own_pitch_and_time_on_any_sound_card() {
    let (mut c, mut e) = engine(RATE);
    c.deck(0, DeckCmd::Load(Arc::new(Track::new(44_100, tone(44_100, 5.0, 440.0), Grid::default())), 0.0));
    c.deck(0, DeckCmd::Play);
    let out = run(&mut e, 2.0);
    assert!((hz(&out) - 440.0).abs() < 0.2);
    assert!((c.state(0).seconds - 2.0).abs() < 0.002 && c.state(0).playing);
    run(&mut e, 4.0);
    assert!(!c.state(0).playing, "stops at the end");
}

#[test]
fn key_lock_changes_tempo_but_not_pitch() {
    for (lock, want) in [(true, 440.0), (false, 475.2)] {
        let (mut c, mut e) = engine(RATE);
        c.deck(0, DeckCmd::Load(Arc::new(Track::new(44_100, tone(44_100, 10.0, 440.0), Grid::default())), 0.0));
        c.deck(0, DeckCmd::KeyLock(lock));
        c.deck(0, DeckCmd::Tempo(1.08));
        c.deck(0, DeckCmd::Play);
        let out = run(&mut e, 4.0);
        assert!((hz(&out) - want).abs() < 1.0, "{} instead of {want}", hz(&out));
        assert!((c.state(0).seconds - 4.32).abs() < 0.002);
        assert!(roughest(&out) < 0.03, "a click of {}", roughest(&out));
    }
}

#[test]
fn starting_stopping_and_jumping_do_not_click() {
    let (mut c, mut e) = engine(RATE);
    c.deck(0, DeckCmd::Load(Arc::new(Track::new(RATE, tone(RATE, 20.0, 100.0), Grid::steady(0.0, 120.0))), 1.003));
    let mut out = vec![];
    for cmd in [DeckCmd::Play, DeckCmd::Seek(7.003), DeckCmd::Pause, DeckCmd::Play, DeckCmd::HotCue(3.001), DeckCmd::LoopBeats(0.25), DeckCmd::CueDown] {
        c.deck(0, cmd);
        out.extend(run(&mut e, 0.4));
    }
    assert!(roughest(&out) < 0.012, "a click of {}", roughest(&out));
    assert!(out[out.len() - 100].decks[0][0] == 0.0 && (c.state(0).seconds - 1.003).abs() < 1e-3);
}

#[test]
fn the_cue_button_works_like_on_a_club_player() {
    let (mut c, mut e) = engine(RATE);
    c.deck(0, DeckCmd::Load(clicks(RATE, 20.0, 0.0, 120.0), 2.0));
    c.deck(0, DeckCmd::CueDown);
    run(&mut e, 0.5);
    assert!(c.state(0).playing && (c.state(0).seconds - 2.5).abs() < 0.01, "plays while held");
    c.deck(0, DeckCmd::CueUp);
    run(&mut e, 0.1);
    assert!(!c.state(0).playing && (c.state(0).seconds - 2.0).abs() < 1e-6, "goes back when released");
    c.deck(0, DeckCmd::Seek(5.1));
    c.deck(0, DeckCmd::CueDown);
    run(&mut e, 0.1);
    assert!((c.state(0).cue - 5.0).abs() < 1e-6, "sets the cue on the closest beat");
}

#[test]
fn a_loop_repeats_exactly_and_ends_when_told() {
    let (mut c, mut e) = engine(RATE);
    c.deck(0, DeckCmd::Load(clicks(RATE, 60.0, 0.0, 120.0), 0.0));
    c.deck(0, DeckCmd::Seek(4.0));
    c.deck(0, DeckCmd::LoopBeats(1.0));
    c.deck(0, DeckCmd::Play);
    let times = hits(&run(&mut e, 10.2), 0);
    assert!(times.windows(2).all(|w| (w[1] - w[0] - 0.5).abs() < 0.001), "{times:?}");
    assert!((4.0..4.5).contains(&c.state(0).seconds));
    c.deck(0, DeckCmd::LoopOff);
    run(&mut e, 2.0);
    assert!(c.state(0).seconds > 5.5);
}

#[test]
fn two_synced_songs_stay_together_for_five_minutes() {
    let (mut c, mut e) = engine(RATE);
    c.deck(0, DeckCmd::Load(clicks(44_100, 320.0, 0.2, 124.0), 0.0));
    c.deck(1, DeckCmd::Load(clicks(48_000, 330.0, 0.37, 127.5), 0.0));
    c.deck(0, DeckCmd::Play);
    run(&mut e, 1.3);
    c.deck(1, DeckCmd::Sync(true));
    c.deck(1, DeckCmd::Play);
    let mut worst = 0.0f64;
    for _ in 0..30 {
        let out = run(&mut e, 10.0);
        let (a, b) = (hits(&out, 0), hits(&out, 1));
        for t in a.iter().filter(|t| (0.1..9.9).contains(*t)) {
            worst = worst.max(b.iter().map(|u| (u - t).abs()).fold(1.0, f64::min));
        }
    }
    // Key lock may place a sound up to 10 ms early or late.
    println!("worst distance between beats: {:.1} ms", worst * 1000.0);
    assert!(worst < 0.012, "{worst}");
    assert!((c.state(1).tempo - 124.0 / 127.5).abs() < 1e-9);
}

#[test]
fn a_synced_song_started_at_its_very_beginning_is_on_the_beat_at_once() {
    for wait in [0.1, 0.3, 0.5, 0.7, 0.9, 1.1] {
        let (mut c, mut e) = engine(RATE);
        c.deck(0, DeckCmd::Load(clicks(RATE, 20.0, 0.685, 126.05), 0.0));
        c.deck(1, DeckCmd::Load(clicks(RATE, 20.0, 0.142, 80.0), 0.0));
        c.deck(0, DeckCmd::Play);
        run(&mut e, wait);
        c.deck(1, DeckCmd::Sync(true));
        c.deck(1, DeckCmd::Play);
        run(&mut e, 0.05);
        let lead = (c.state(0).seconds - 0.685) * 126.05 / 60.0 / 2.0;
        let own = (c.state(1).seconds - 0.142) * 80.0 / 60.0;
        let off = (lead - own) - (lead - own).round();
        assert!(off.abs() < 0.01, "{off} beats apart after {wait} s");
    }
}

#[test]
fn a_nudge_moves_a_synced_deck_and_it_stays_there() {
    let (mut c, mut e) = engine(RATE);
    for (d, bpm) in [(0, 120.0), (1, 60.5)] {
        c.deck(d, DeckCmd::Load(clicks(RATE, 60.0, 0.0, bpm), 0.0));
        c.deck(d, DeckCmd::Sync(d == 1));
        c.deck(d, DeckCmd::Play);
    }
    run(&mut e, 1.0);
    assert!((c.state(1).tempo - 60.0 / 60.5).abs() < 1e-9, "half the tempo counts as the same");
    let gap = |c: &Control| c.state(1).seconds * 60.5 / 60.0 - c.state(0).seconds;
    assert!(gap(&c).abs() < 0.002);
    c.deck(1, DeckCmd::Bend(0.05));
    run(&mut e, 0.5);
    c.deck(1, DeckCmd::Bend(0.0));
    run(&mut e, 5.0);
    assert!((gap(&c) - 0.025).abs() < 0.003, "{}", gap(&c));
}

#[test]
fn stems_mute_and_decks_mix() {
    let (mut c, mut e) = engine(RATE);
    let n = RATE as usize * 4;
    let t = Arc::new(Track::new(RATE, vec![[10_000; 2]; n], Grid::default()));
    assert!(t.add_stems(0, vec![[[6_000; 2], [3_000; 2], [500; 2]]; n].into()));
    c.deck(0, DeckCmd::Load(t, 0.0));
    c.deck(0, DeckCmd::Play);
    let last = |e: &mut Engine| run(e, 0.1).last().unwrap().master[0] * 32_768.0;
    assert!((last(&mut e) - 10_000.0).abs() < 1.0);
    c.deck(0, DeckCmd::Stem(Stem::Vocals, 0.0));
    assert!((last(&mut e) - 4_000.0).abs() < 1.0);
    c.deck(0, DeckCmd::Stem(Stem::Drums, 0.0));
    c.deck(0, DeckCmd::Stem(Stem::Bass, 0.0));
    assert!((last(&mut e) - 500.0).abs() < 1.0);
    c.deck(0, DeckCmd::Side(-1));
    c.send(Cmd::Crossfader(1.0));
    c.deck(0, DeckCmd::Headphones(true));
    let o = *run(&mut e, 0.1).last().unwrap();
    assert!(o.master == [0.0; 2] && (o.phones[0] * 32_768.0 - 500.0).abs() < 1.0);
}

#[test]
fn scratching_follows_the_hand_and_holding_still_is_silent() {
    let (mut c, mut e) = engine(RATE);
    c.deck(0, DeckCmd::Load(Arc::new(Track::new(RATE, tone(RATE, 20.0, 200.0), Grid::default())), 5.0));
    c.deck(0, DeckCmd::Play);
    run(&mut e, 0.5);
    c.deck(0, DeckCmd::Scratch(Some(-2.0)));
    run(&mut e, 1.0);
    assert!((c.state(0).seconds - 3.5).abs() < 0.02, "{}", c.state(0).seconds);
    c.deck(0, DeckCmd::Scratch(Some(0.0)));
    assert!(run(&mut e, 0.2).last().unwrap().decks[0][0].abs() < 1e-3);
    c.deck(0, DeckCmd::Scratch(None));
    let out = run(&mut e, 1.0);
    assert!((hz(&out[RATE as usize / 2..]) - 200.0).abs() < 0.5);
}

/// The whole engine must be far faster than real time. Loose limit: other programs may be busy.
#[test]
fn four_decks_leave_plenty_of_time() {
    let (mut c, mut e) = engine(RATE);
    for d in 0..DECKS {
        c.deck(d, DeckCmd::Load(clicks(44_100, 30.0, 0.0, 120.0 + d as f64), 0.0));
        c.deck(d, DeckCmd::Tempo(1.05));
        c.deck(d, DeckCmd::Filter(0.3));
        c.deck(d, DeckCmd::Play);
    }
    let start = std::time::Instant::now();
    run(&mut e, 10.0);
    let times = 10.0 / start.elapsed().as_secs_f64();
    println!("four decks: {times:.0} times faster than real time");
    assert!(cfg!(debug_assertions) || times > 5.0, "only {times:.1} times real time");
}

/// Prints where the time goes: `cargo test --release speed_by_part -- --ignored --nocapture`.
#[test]
#[ignore]
fn speed_by_part() {
    let noise = |rate: u32| Arc::new(Track::new(rate, (0..rate as usize * 30).map(|i| [((i * 7919) % 20_000) as i16 - 10_000; 2]).collect(), Grid::steady(0.0, 120.0)));
    let muted = noise(44_100);
    for b in 0..muted.blocks() {
        let n = (muted.len() - b * track::BLOCK).min(track::BLOCK);
        muted.add_stems(b, vec![[[100; 2]; 3]; n].into());
    }
    let cases: [(&str, Arc<Track>, Vec<DeckCmd>); 5] = [
        ("plain", noise(44_100), vec![DeckCmd::KeyLock(false)]),
        ("key lock", noise(44_100), vec![DeckCmd::Tempo(1.05)]),
        ("one stem off", muted, vec![DeckCmd::Stem(Stem::Vocals, 0.0)]),
        ("eq", noise(44_100), vec![DeckCmd::Eq(0, -0.5), DeckCmd::Eq(1, 0.5), DeckCmd::Eq(2, 0.5)]),
        ("filter", noise(44_100), vec![DeckCmd::Filter(0.3)]),
    ];
    for (name, t, cmds) in cases {
        let (mut c, mut e) = engine(RATE);
        c.deck(0, DeckCmd::Load(t, 0.0));
        cmds.into_iter().for_each(|cmd| assert!(c.deck(0, cmd)));
        c.deck(0, DeckCmd::Play);
        let start = std::time::Instant::now();
        e.process(RATE as usize * 10, |_, _| ());
        println!("{name}: {:.0} times real time", 10.0 / start.elapsed().as_secs_f64());
    }
}
