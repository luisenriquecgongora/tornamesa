//! Plans how one song goes into the next, the way a DJ would: on a phrase, on the beat, one bass line
//! and one voice at a time. Only plans; the app carries them out with the normal deck controls.
use crate::Track;

/// Where the music of a song starts and ends, in seconds, without the silence and fade around it.
pub fn edges(track: &Track) -> (f64, f64) {
    let slice = (track.rate / 4) as usize;
    // Every eighth sample is plenty to tell loud from quiet.
    let power = |s: &[[i16; 2]]| s.iter().step_by(8).map(|f| (f[0] as f32).powi(2) + (f[1] as f32).powi(2)).sum::<f32>() / (s.len() / 8 + 1) as f32;
    let all: Vec<f32> = track.sound().chunks(slice.max(1)).map(power).collect();
    let mut sorted = all.clone();
    sorted.sort_by(f32::total_cmp);
    // A tenth as strong as the loud parts (-20 dB) is where a listener stops hearing "the song".
    let floor = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0) * 0.01;
    let first = all.iter().position(|p| *p > floor).unwrap_or(0);
    let last = all.iter().rposition(|p| *p > floor).map_or(all.len(), |i| i + 1);
    let end = track.len() as f64 / track.rate as f64;
    (first as f64 / 4.0, (last as f64 / 4.0).min(end))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Both songs in time together.
    Blend,
    /// The tempos are too far apart: filter the old song away and start the new one on its first beat.
    Cut,
    /// No beat is known: a plain fade.
    Fade,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub kind: Kind,
    /// Where in the old song the change starts and ends, in seconds.
    pub from: f64,
    pub to: f64,
    /// Where the new song starts playing.
    pub enter: f64,
}

/// How far a song may be sped up or slowed down before it sounds wrong.
const REACH: f64 = 0.08;
/// Beats in a phrase; dance music changes on these.
const PHRASE: f64 = 16.0;

/// Speed that puts `own` in time with `lead`, counting half and double tempo as the same.
pub fn match_speed(lead: f64, own: f64) -> f64 {
    [0.5, 1.0, 2.0].map(|t| lead * t / own).into_iter().min_by(|a, b| a.ln().abs().total_cmp(&b.ln().abs())).unwrap_or(1.0)
}

/// The change from `old`, now at `now` seconds, to `new`. With `soon` it starts at the next bar
/// instead of near the end of the song.
pub fn plan(old: &Track, old_edges: (f64, f64), now: f64, new: &Track, new_edges: (f64, f64), soon: bool) -> Plan {
    let end = old_edges.1;
    let fade = |s: f64| {
        let from = if soon { now + 0.2 } else { (end - s).max(now) };
        Plan { kind: Kind::Fade, from, to: (from + s).min(end).max(from + 0.5), enter: new_edges.0 }
    };
    let (Some(a), Some(b)) = (old.grid(), new.grid()) else { return fade(8.0) };
    // The bar the new song's music starts in.
    let bar = b.beat_at(new_edges.0 + 0.05).map(|x| (x / 4.0).floor() * 4.0);
    let enter = bar.and_then(|x| b.time_of(x).filter(|t| *t >= 0.0).or_else(|| b.time_of(x + 4.0)));
    let (Some(enter), Some(lead), Some(first)) = (enter, a.bpm_at(end), a.beat_at(old_edges.0 + 0.05)) else { return fade(8.0) };
    let own = b.bpm_at(enter).unwrap_or(lead);
    let blend = (match_speed(lead, own) - 1.0).abs() <= REACH;
    // Phrases are counted from the bar the old song starts in.
    let zero = (first / 4.0).floor() * 4.0;
    let step = if soon { 4.0 } else { PHRASE };
    let (Some(last), Some(here)) = (a.beat_at(end), a.beat_at(now)) else { return fade(8.0) };
    // A start that is just passing still counts, or it would be dropped at the last moment.
    let here = here - 0.1;
    let up = |x: f64| zero + ((x - zero) / step).ceil() * step;
    let lengths: &[f64] = if blend { &[64.0, 32.0, 16.0, 8.0] } else { &[8.0, 4.0] };
    for beats in lengths {
        let from = if soon { up(here) } else { zero + ((last + 0.5 - beats - zero) / step).floor() * step };
        if from < here || from + beats > last + 0.5 {
            continue;
        }
        if let (Some(s), Some(e)) = (a.time_of(from), a.time_of(from + beats)) {
            return Plan { kind: if blend { Kind::Blend } else { Kind::Cut }, from: s, to: e, enter };
        }
    }
    fade(4.0f64.min((end - now).max(0.5)))
}

/// Positions of one deck's controls during a change. Knobs go from -1 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hands {
    pub fader: f32,
    pub low: f32,
    pub high: f32,
    pub filter: f32,
    pub vocals: f32,
}

impl Hands {
    pub const NEUTRAL: Hands = Hands { fader: 1.0, low: 0.0, high: 0.0, filter: 0.0, vocals: 1.0 };
}

/// 0 before `a`, 1 after `b`, smooth in between.
fn ramp(x: f64, a: f64, b: f64) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    (t * t * (3.0 - 2.0 * t)) as f32
}

/// Where the controls of the old and the new song stand when `x` (0 to 1) of the change is done.
pub fn hands(kind: Kind, x: f64) -> (Hands, Hands) {
    let n = Hands::NEUTRAL;
    match kind {
        Kind::Blend => {
            // Bass, then voice, change over in the middle: two at once turn to mud.
            let bass = ramp(x, 0.485, 0.515);
            let voice = ramp(x, 0.44, 0.5);
            (
                Hands { fader: 1.0 - ramp(x, 0.7, 1.0), low: -bass, high: -0.6 * ramp(x, 0.5, 0.9), filter: 0.6 * ramp(x, 0.7, 1.0), vocals: 1.0 - ramp(x, 0.5, 0.56) },
                Hands { fader: ramp(x, 0.0, 0.3), low: bass - 1.0, high: 0.5 * (ramp(x, 0.2, 0.5) - 1.0), filter: 0.0, vocals: voice },
            )
        }
        Kind::Cut => (Hands { fader: 1.0 - 0.8 * ramp(x, 0.4, 1.0), filter: 0.8 * ramp(x, 0.0, 1.0), ..n }, n),
        Kind::Fade => (Hands { fader: 1.0 - ramp(x, 0.2, 1.0), ..n }, Hands { fader: ramp(x, 0.0, 0.8), ..n }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Grid;

    fn song(seconds: f64, music: (f64, f64), grid: Grid) -> Track {
        let loud = |i: usize| (music.0..music.1).contains(&(i as f64 / 8_000.0));
        Track::new(8_000, (0..(seconds * 8_000.0) as usize).map(|i| if loud(i) { [if i % 20 < 10 { 9_000 } else { -9_000 }; 2] } else { [3; 2] }).collect(), grid)
    }
    fn planned(a: &Track, now: f64, b: &Track, soon: bool) -> Plan {
        plan(a, edges(a), now, b, edges(b), soon)
    }

    #[test]
    fn silence_around_a_song_is_left_out() {
        assert_eq!(edges(&song(60.0, (2.0, 50.0), Grid::default())), (2.0, 50.0));
        assert_eq!(edges(&Track::new(8_000, vec![], Grid::default())), (0.0, 0.0));
    }

    #[test]
    fn a_blend_sits_on_phrases_and_ends_with_the_music() {
        // 120 beats a minute: a phrase of 16 beats is 8 seconds.
        let (a, b) = (song(200.0, (1.0, 190.0), Grid::steady(1.0, 120.0)), song(200.0, (2.0, 190.0), Grid::steady(0.5, 125.0)));
        let p = planned(&a, 10.0, &b, false);
        assert_eq!((p.kind, p.from, p.to), (Kind::Blend, 153.0, 185.0));
        assert!((p.enter - (0.5 + 0.0 * 1.92)).abs() < 1e-9 || (p.enter - 2.42).abs() < 1e-9, "{p:?}");
        assert_eq!(planned(&a, 160.0, &b, false).to - planned(&a, 160.0, &b, false).from, 16.0, "late: a shorter change");
        assert_eq!(planned(&a, 153.03, &b, false).from, 153.0, "still the same plan when its moment comes");
        let soon = planned(&a, 10.0, &b, true);
        assert_eq!((soon.from, soon.to), (11.0, 43.0), "at the next bar");
    }

    #[test]
    fn songs_that_do_not_fit_are_not_forced_together() {
        let a = song(100.0, (0.0, 100.0), Grid::steady(0.0, 120.0));
        assert_eq!(planned(&a, 5.0, &song(90.0, (0.0, 90.0), Grid::steady(0.0, 98.0)), false).kind, Kind::Cut);
        assert_eq!(planned(&a, 5.0, &song(90.0, (0.0, 90.0), Grid::steady(0.0, 61.0)), false).kind, Kind::Blend, "half the tempo fits");
        let p = planned(&a, 5.0, &song(90.0, (0.0, 90.0), Grid::default()), false);
        assert_eq!((p.kind, p.from, p.to), (Kind::Fade, 92.0, 100.0));
        let end = planned(&a, 99.5, &song(90.0, (0.0, 90.0), Grid::default()), false);
        assert!(end.from >= 99.5 && end.to > end.from);
    }

    #[test]
    fn there_is_never_two_basses_or_two_voices_and_never_silence() {
        for i in 0..=100 {
            let x = i as f64 / 100.0;
            let (a, b) = hands(Kind::Blend, x);
            assert!(a.low.min(b.low) < -0.45, "bass at {x}");
            assert!(a.fader.max(b.fader) > 0.99, "volume at {x}");
            assert!(a.vocals == 1.0 || b.vocals == 1.0 || (a.vocals + b.vocals) > 0.4, "voice at {x}");
        }
        for kind in [Kind::Blend, Kind::Cut, Kind::Fade] {
            assert_eq!(hands(kind, 0.0).0, Hands::NEUTRAL, "{kind:?} starts without a jump");
            assert_eq!(hands(kind, 1.0).1, Hands::NEUTRAL, "{kind:?} leaves the new song as it is");
        }
    }
}
