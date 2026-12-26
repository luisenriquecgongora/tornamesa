//! Turns raw console traffic into a short description. Pure, so it is tested.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Midi { port: usize, bytes: Vec<u8> },
    Hid { device: usize, bytes: Vec<u8> },
}

/// Every value each HID byte took: (device, length, first byte) -> per byte, the values seen.
type HidSeen = BTreeMap<(usize, usize, u8), Vec<BTreeSet<u8>>>;

fn hid_seen(events: &[Event]) -> HidSeen {
    let mut seen = HidSeen::new();
    for e in events {
        if let Event::Hid { device, bytes } = e {
            let first = bytes.first().copied().unwrap_or(0);
            let slots = seen.entry((*device, bytes.len(), first)).or_insert_with(|| vec![BTreeSet::new(); bytes.len()]);
            slots.iter_mut().zip(bytes).for_each(|(s, b)| {
                s.insert(*b);
            });
        }
    }
    seen
}

/// What a control sent, leaving out what the console sends when nobody touches it.
pub fn describe(idle: &[Event], events: &[Event]) -> Vec<String> {
    let mut out = Vec::new();
    // MIDI: one line per status and first data byte, with the range of the second.
    let mut midi: BTreeMap<(usize, u8, u8), (usize, u8, u8)> = BTreeMap::new();
    for e in events.iter().filter(|e| !idle.contains(e)) {
        if let Event::Midi { port, bytes } = e {
            let at = |i: usize| bytes.get(i).copied().unwrap_or(0);
            let v = midi.entry((*port, at(0), at(1))).or_insert((0, 255, 0));
            *v = (v.0 + 1, v.1.min(at(2)), v.2.max(at(2)));
        }
    }
    for ((port, status, d1), (n, lo, hi)) in midi {
        let kind = match status >> 4 {
            0x8 => "note off",
            0x9 => "note on",
            0xB => "control change",
            0xE => "pitch bend",
            0xF => "system",
            _ => "other",
        };
        out.push(format!("MIDI port {port}: {status:02X} {d1:02X} ({kind}, channel {}, number {d1}) x{n}, value {lo}..{hi}", (status & 0xf) + 1));
    }
    // HID: bytes that took a value never seen while idle.
    let base = hid_seen(idle);
    for (key, slots) in hid_seen(events) {
        let quiet = base.get(&key);
        let changed: Vec<String> = slots
            .iter()
            .enumerate()
            .filter(|(i, s)| quiet.map_or(s.len() > 1, |q| !s.is_subset(&q[*i])))
            .map(|(i, s)| format!("byte {i}: {} values {:02X}..{:02X}", s.len(), s.first().unwrap_or(&0), s.last().unwrap_or(&0)))
            .collect();
        if !changed.is_empty() {
            out.push(format!("HID device {} report {:02X} ({} bytes): {}", key.0, key.2, key.1, changed.join(", ")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn midi(b: [u8; 3]) -> Event {
        Event::Midi { port: 0, bytes: b.to_vec() }
    }
    fn hid(b: &[u8]) -> Event {
        Event::Hid { device: 0, bytes: b.to_vec() }
    }

    #[test]
    fn midi_messages_are_grouped_with_their_range() {
        let lines = describe(&[], &[midi([0xB0, 0x22, 65]), midi([0xB0, 0x22, 63]), midi([0x91, 0x0B, 127])]);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("note on, channel 2, number 11) x1"), "{}", lines[0]);
        assert!(lines[1].contains("x2, value 63..65"), "{}", lines[1]);
    }

    #[test]
    fn traffic_seen_while_idle_is_left_out() {
        let idle = [midi([0xB0, 1, 5]), hid(&[1, 0, 9]), hid(&[1, 1, 9])];
        assert!(describe(&idle, &idle).is_empty());
        let lines = describe(&idle, &[hid(&[1, 0, 9]), hid(&[1, 1, 40])]);
        assert_eq!(lines, ["HID device 0 report 01 (3 bytes): byte 2: 2 values 09..28"]);
    }
}
