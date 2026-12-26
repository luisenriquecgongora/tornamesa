//! Understands what a DJ console sends (MIDI), and learns which control sends what.
//! Every console is different, so nothing is assumed: the person touches a control and it is remembered.

/// One MIDI message: status, first and second value.
pub type Message = [u8; 3];

/// What kind of thing a function needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Pressed and let go.
    Button,
    /// A fader or knob with two ends.
    Slider,
    /// A wheel that turns for ever.
    Wheel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Button,
    /// 0 to 127.
    Slider,
    /// 0 to 16383, sent as two messages 32 apart.
    FineSlider,
    /// 0 to 16383, sent as a pitch-bend message.
    Bend,
    /// Steps around 64: 65 is one step forward, 63 one back.
    WheelMiddle,
    /// Steps from 0: 1 is one step forward, 127 one back.
    WheelZero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub status: u8,
    pub data: u8,
    pub kind: Kind,
    /// The far end sends the low number.
    pub reversed: bool,
    /// Steps in one full turn of a wheel.
    pub steps: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Press(bool),
    /// 0 to 1.
    Value(f32),
    Steps(i32),
}

const NOTE_OFF: u8 = 0x80;
const NOTE_ON: u8 = 0x90;
const CHANGE: u8 = 0xB0;
const BEND: u8 = 0xE0;

/// "Note off" and "note on with 0" both mean let go; bring them to one form.
fn tidy([s, d, v]: Message) -> Message {
    if s & 0xF0 == NOTE_OFF { [NOTE_ON | (s & 0x0F), d, 0] } else { [s, d, v] }
}

fn steps(kind: Kind, v: u8) -> i32 {
    match kind {
        Kind::WheelMiddle => v as i32 - 64,
        _ if v < 64 => v as i32,
        _ => v as i32 - 128,
    }
}

/// Finds the control somebody just used, from everything that arrived meanwhile. A slider has to be
/// left at its far end (up, right or plus), and a jog wheel turned once round.
pub fn learn(need: Need, heard: &[Message]) -> Option<Binding> {
    let heard: Vec<Message> = heard.iter().copied().map(tidy).filter(|m| m[0] < 0xF0).collect();
    let is = |m: &&Message, kind: u8| m[0] & 0xF0 == kind;
    if need == Need::Button {
        let press = heard.iter().find(|m| is(m, NOTE_ON) && m[2] > 0).or_else(|| heard.iter().find(|m| is(m, CHANGE) && m[2] == 127))?;
        return Some(Binding { status: press[0], data: press[1], kind: Kind::Button, reversed: false, steps: 0 });
    }
    // The control that said most is the one that was moved.
    let mut counts: Vec<((u8, u8), usize)> = Vec::new();
    for m in heard.iter().filter(|m| is(m, CHANGE) || (need == Need::Slider && is(m, BEND))) {
        let id = (m[0], if m[0] & 0xF0 == BEND { 0 } else { m[1] });
        match counts.iter_mut().find(|c| c.0 == id) {
            Some(c) => c.1 += 1,
            None => counts.push((id, 1)),
        }
    }
    let &((status, data), _) = counts.iter().max_by_key(|c| c.1)?;
    let last = |d: u8| heard.iter().rev().find(|m| m[0] == status && m[1] == d).map(|m| m[2]);
    if need == Need::Wheel {
        let values: Vec<u8> = heard.iter().filter(|m| m[0] == status && m[1] == data).map(|m| m[2]).collect();
        let near_middle = values.iter().filter(|v| (32..96).contains(*v)).count() * 2 > values.len();
        let kind = if near_middle { Kind::WheelMiddle } else { Kind::WheelZero };
        let turned: i32 = values.iter().map(|v| steps(kind, *v)).sum();
        return Some(Binding { status, data, kind, reversed: turned < 0, steps: turned.unsigned_abs().max(1) });
    }
    if status & 0xF0 == BEND {
        let high = heard.iter().rev().find(|m| m[0] == status)?[2];
        return Some(Binding { status, data: 0, kind: Kind::Bend, reversed: high < 64, steps: 0 });
    }
    // Two controls exactly 32 apart that move together are one fine slider.
    let partner = |d: u8| counts.iter().any(|c| c.0 == (status, d));
    let (data, kind) = match data {
        d if d < 32 && partner(d + 32) => (d, Kind::FineSlider),
        d if (32..64).contains(&d) && partner(d - 32) => (d - 32, Kind::FineSlider),
        d => (d, Kind::Slider),
    };
    Some(Binding { status, data, kind, reversed: last(data)? < 64, steps: 0 })
}

/// Turns messages into events for the controls that were learned.
#[derive(Default)]
pub struct Reader {
    /// Upper halves of fine sliders: (status, control, value).
    upper: Vec<(u8, u8, u8)>,
}

impl Reader {
    /// What a message means for one binding, if it is about it.
    pub fn read(&mut self, b: &Binding, message: Message) -> Option<Event> {
        let [status, data, v] = tidy(message);
        if status != b.status {
            return None;
        }
        let value = |x: u32, top: f32| {
            let x = x as f32 / top;
            Some(Event::Value(if b.reversed { 1.0 - x } else { x }))
        };
        match b.kind {
            Kind::Bend => value((v as u32) << 7 | data as u32, 16_383.0),
            Kind::FineSlider if data == b.data => {
                self.upper.retain(|u| (u.0, u.1) != (status, data));
                self.upper.push((status, data, v));
                None
            }
            Kind::FineSlider if data == b.data + 32 => {
                let upper = self.upper.iter().find(|u| (u.0, u.1) == (status, b.data))?.2;
                value((upper as u32) << 7 | v as u32, 16_383.0)
            }
            _ if data != b.data => None,
            Kind::Button => Some(Event::Press(v > 0)),
            Kind::Slider => value(v as u32, 127.0),
            _ => Some(Event::Steps(if b.reversed { -steps(b.kind, v) } else { steps(b.kind, v) })),
        }
    }
}

/// The message that turns a button's light on or off, for buttons that send notes.
pub fn light(b: &Binding, on: bool) -> Option<Message> {
    (b.kind == Kind::Button && b.status & 0xF0 == NOTE_ON).then_some([b.status, b.data, if on { 127 } else { 0 }])
}

/// Turns jog steps into speed, and notices when the wheel stops.
#[derive(Clone, Copy, Debug, Default)]
pub struct Jog {
    pub touched: bool,
    last_s: f64,
    speed: f64,
    moving: bool,
}

/// What a jog wheel asks of its deck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JogMove {
    Scratch(Option<f64>),
    Bend(f64),
}

/// One turn of a 33⅓ rpm record.
const TURN_S: f64 = 1.8;

impl Jog {
    pub fn touch(&mut self, on: bool, now_s: f64) -> JogMove {
        *self = Jog { touched: on, last_s: now_s, speed: 0.0, moving: false };
        JogMove::Scratch(on.then_some(0.0))
    }

    pub fn turn(&mut self, steps: i32, per_turn: u32, now_s: f64) -> JogMove {
        // The first step after a rest says nothing about speed yet: assume a short time.
        let dt = if self.moving { (now_s - self.last_s).clamp(0.001, 0.1) } else { 0.01 };
        let speed = steps as f64 / per_turn.max(1) as f64 * TURN_S / dt;
        self.speed = if self.moving { self.speed + (speed - self.speed) * (1.0 - (-dt / 0.03).exp()) } else { speed };
        (self.last_s, self.moving) = (now_s, true);
        if self.touched { JogMove::Scratch(Some(self.speed)) } else { JogMove::Bend((self.speed * 0.08).clamp(-0.12, 0.12)) }
    }

    /// Call regularly: a wheel says nothing when it stops.
    pub fn rest(&mut self, now_s: f64) -> Option<JogMove> {
        if !self.moving || now_s - self.last_s < 0.05 {
            return None;
        }
        (self.moving, self.speed) = (false, 0.0);
        Some(if self.touched { JogMove::Scratch(Some(0.0)) } else { JogMove::Bend(0.0) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_button_is_learned_pressed_and_lit() {
        let b = learn(Need::Button, &[[0xF8, 0, 0], [0x90, 11, 127], [0x80, 11, 64]]).unwrap();
        let mut r = Reader::default();
        assert_eq!(r.read(&b, [0x90, 11, 127]), Some(Event::Press(true)));
        assert_eq!((r.read(&b, [0x90, 11, 0]), r.read(&b, [0x80, 11, 64])), (Some(Event::Press(false)), Some(Event::Press(false))));
        assert_eq!((r.read(&b, [0x91, 11, 127]), r.read(&b, [0x90, 12, 127])), (None, None), "another deck or button");
        assert_eq!(light(&b, true), Some([0x90, 11, 127]));
        assert_eq!(learn(Need::Button, &[]), None);
    }

    #[test]
    fn a_fine_slider_joins_its_two_halves() {
        let mut heard = vec![[0x90, 1, 127]];
        heard.extend((0..=127u8).flat_map(|v| [[0xB0, 19, v], [0xB0, 51, 127]]));
        let b = learn(Need::Slider, &heard).unwrap();
        assert_eq!((b.kind, b.data, b.reversed), (Kind::FineSlider, 19, false));
        let mut r = Reader::default();
        assert_eq!(r.read(&b, [0xB0, 51, 0]), None, "half a value is no value");
        assert_eq!(r.read(&b, [0xB0, 19, 127]), None);
        assert_eq!(r.read(&b, [0xB0, 51, 127]), Some(Event::Value(1.0)));
    }

    #[test]
    fn a_slider_that_counts_down_is_reversed() {
        let b = learn(Need::Slider, &[[0xB1, 7, 90], [0xB1, 7, 40], [0xB1, 7, 0]]).unwrap();
        assert_eq!(b.kind, Kind::Slider);
        assert_eq!(Reader::default().read(&b, [0xB1, 7, 0]), Some(Event::Value(1.0)));
        let bend = learn(Need::Slider, &[[0xE0, 5, 64], [0xE0, 127, 127]]).unwrap();
        assert_eq!(Reader::default().read(&bend, [0xE0, 127, 127]), Some(Event::Value(1.0)));
    }

    #[test]
    fn both_kinds_of_wheel_are_told_apart() {
        let jog = learn(Need::Wheel, &[[0xB0, 34, 66]; 100]).unwrap();
        assert_eq!((jog.kind, jog.steps, jog.reversed), (Kind::WheelMiddle, 200, false));
        assert_eq!(Reader::default().read(&jog, [0xB0, 34, 61]), Some(Event::Steps(-3)));
        let browse = learn(Need::Wheel, &[[0xB6, 64, 1], [0xB6, 64, 2]]).unwrap();
        assert_eq!((browse.kind, Reader::default().read(&browse, [0xB6, 64, 127])), (Kind::WheelZero, Some(Event::Steps(-1))));
    }

    #[test]
    fn the_jog_scratches_when_touched_and_pushes_when_not() {
        let mut j = Jog::default();
        assert_eq!(j.touch(true, 0.0), JogMove::Scratch(Some(0.0)));
        // 400 steps a turn, one record turn takes 1.8 s: 10 ms at normal speed is 2.2 steps.
        let mut last = JogMove::Bend(0.0);
        for i in 1..=100 {
            last = j.turn(if i % 9 < 2 { 3 } else { 2 }, 400, i as f64 * 0.01);
        }
        assert!(matches!(last, JogMove::Scratch(Some(s)) if (s - 1.0).abs() < 0.2), "{last:?}");
        assert_eq!((j.rest(1.02), j.rest(1.06), j.rest(1.2)), (None, Some(JogMove::Scratch(Some(0.0))), None));
        assert_eq!(j.touch(false, 1.3), JogMove::Scratch(None));
        assert!(matches!(j.turn(-2, 400, 1.4), JogMove::Bend(b) if b < 0.0));
        assert_eq!(j.rest(1.5), Some(JogMove::Bend(0.0)));
    }
}
