//! Writes Pioneer ANLZ analysis files (`ANLZ0000.DAT` / `.EXT`): path, beat grid, cue points and
//! waveforms. All values are big-endian. Layouts follow rekordbox's own files (checked byte for
//! byte by the oracle test below), Deep Symmetry's ANLZ notes and rekordcrate (MPL-2.0, used only
//! as a reference); see docs/RESEARCH.md.

use crate::rekordbox_xml::{Mark, Tempo};
use crate::serato::{Cue as SeratoCue, GridMarker, Loop as SeratoLoop};

/// A beat as players store it: position in the bar (1-4), tempo and time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Beat {
    pub number: u8,
    pub bpm: f64,
    pub time_ms: u32,
}

/// A cue point or loop to write.
#[derive(Debug, Clone, PartialEq)]
pub struct CuePoint {
    /// 0 for a memory cue, 1 for hot cue A, 2 for B, ...
    pub hot_cue: u8,
    pub time_ms: u32,
    pub loop_end_ms: Option<u32>,
    /// Colour from the source; written as the nearest rekordbox palette colour.
    pub rgb: Option<[u8; 3]>,
    pub comment: String,
}

/// Waveforms in the players' encodings; any can be missing until the audio is analysed.
#[derive(Debug, Clone, Default)]
pub struct Waveforms {
    /// PWAV: 400 columns, height in the low 5 bits, whiteness in the high 3.
    pub preview: Option<Vec<u8>>,
    /// PWV2: 100 columns, height in the low 4 bits.
    pub tiny: Option<Vec<u8>>,
    /// PWV3: 150 entries per second, encoded like PWAV.
    pub detail: Option<Vec<u8>>,
    /// PWV4: 1200 columns of 6 bytes.
    pub color_preview: Option<Vec<u8>>,
    /// PWV5: 150 entries per second, 16 bits each (RGB 3+3+3 bits, height 5 bits).
    pub color_detail: Option<Vec<u16>>,
}

pub struct Track<'a> {
    /// The path as the player sees it: `/Music/House/song.mp3`.
    pub player_path: &'a str,
    pub beats: &'a [Beat],
    pub cues: &'a [CuePoint],
    pub waveforms: &'a Waveforms,
}

/// rekordbox's hot cue colours, code 0x01..=0x3E (0 means "no colour", shown green).
pub const HOT_CUE_PALETTE: [u32; 62] = [
    0x305aff, 0x5073ff, 0x508cff, 0x50a0ff, 0x50b4ff, 0x50b0f2, 0x50aee8, 0x45acdb, 0x00e0ff, 0x19daf0, 0x32d2e6, 0x21b4b9,
    0x20aaa0, 0x1fa392, 0x19a08c, 0x14a584, 0x14aa7d, 0x10b176, 0x30d26e, 0x37de5a, 0x3ceb50, 0x28e214, 0x7dc13d, 0x8cc832,
    0x9bd723, 0xa5e116, 0xa5dc0a, 0xaad208, 0xb4c805, 0xb4be04, 0xbab404, 0xc3af04, 0xe1aa00, 0xffa000, 0xff9600, 0xff8c00,
    0xff7500, 0xe0641b, 0xe0461e, 0xe0301e, 0xe02823, 0xe62828, 0xff376f, 0xff2d6f, 0xff127b, 0xf51e8c, 0xeb2da0, 0xe637b4,
    0xde44cf, 0xde448d, 0xe630b4, 0xe619dc, 0xe600ff, 0xdc00ff, 0xcc00ff, 0xb432ff, 0xb93cff, 0xc542ff, 0xaa5aff, 0xaa72ff,
    0x8272ff, 0x6473ff,
];

/// Nearest palette colour: (code, rgb).
pub fn palette_color(rgb: [u8; 3]) -> (u8, [u8; 3]) {
    let dist = |c: u32| {
        let d = |a: u8, b: u32| (a as i32 - b as i32).pow(2);
        d(rgb[0], c >> 16 & 0xff) + d(rgb[1], c >> 8 & 0xff) + d(rgb[2], c & 0xff)
    };
    let (i, c) = HOT_CUE_PALETTE.iter().enumerate().min_by_key(|(_, c)| dist(**c)).expect("palette is not empty");
    ((i + 1) as u8, [(c >> 16) as u8, (c >> 8) as u8, *c as u8])
}

fn utf16be_nul(s: &str) -> Vec<u8> {
    let mut v: Vec<u8> = s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
    v.extend([0, 0]);
    v
}

/// One tagged section: fourcc, header length, total length, extra header bytes, body.
fn tag(fourcc: &[u8; 4], extra_header: &[u8], body: &[u8]) -> Vec<u8> {
    let len_header = 12 + extra_header.len() as u32;
    let mut v = fourcc.to_vec();
    v.extend(len_header.to_be_bytes());
    v.extend((len_header + body.len() as u32).to_be_bytes());
    v.extend(extra_header);
    v.extend(body);
    v
}

fn be(parts: &[u32]) -> Vec<u8> {
    parts.iter().flat_map(|p| p.to_be_bytes()).collect()
}

/// The PMAI file header (as rekordbox writes it) followed by the sections.
pub fn file(sections: &[Vec<u8>]) -> Vec<u8> {
    let body: usize = sections.iter().map(Vec::len).sum();
    let mut v = b"PMAI".to_vec();
    v.extend(be(&[28, (28 + body) as u32, 1, 0x0001_0000, 0x0001_0000, 0]));
    for s in sections {
        v.extend(s);
    }
    v
}

pub fn path_tag(player_path: &str) -> Vec<u8> {
    let p = utf16be_nul(player_path);
    tag(b"PPTH", &be(&[p.len() as u32]), &p)
}

pub fn beat_grid_tag(beats: &[Beat]) -> Vec<u8> {
    let body: Vec<u8> = beats
        .iter()
        .flat_map(|b| {
            let mut e = (b.number as u16).to_be_bytes().to_vec();
            e.extend(((b.bpm * 100.0).round() as u16).to_be_bytes());
            e.extend(b.time_ms.to_be_bytes());
            e
        })
        .collect();
    tag(b"PQTZ", &be(&[0, 0x0008_0000, beats.len() as u32]), &body)
}

fn cue_order(i: usize, n: usize) -> (u16, u16) {
    let first = if i == 0 { 0xffff } else if i == 1 { 0 } else { i as u16 };
    let last = if i + 1 == n { 0xffff } else { i as u16 + 1 };
    (first, last)
}

/// PCOB: the cue list older players read. `hot` picks hot cues (true) or memory cues (false).
pub fn cue_list_tag(cues: &[CuePoint], hot: bool) -> Vec<u8> {
    let list: Vec<&CuePoint> = cues.iter().filter(|c| (c.hot_cue > 0) == hot).collect();
    let mut body = Vec::new();
    for (i, c) in list.iter().enumerate() {
        let (first, last) = cue_order(i, list.len());
        let mut extra = be(&[c.hot_cue as u32, 0, 0x0010_0000]);
        extra.extend(first.to_be_bytes());
        extra.extend(last.to_be_bytes());
        let mut e = vec![if c.loop_end_ms.is_some() { 2 } else { 1 }, 0, 0x03, 0xe8];
        e.extend(c.time_ms.to_be_bytes());
        e.extend(c.loop_end_ms.unwrap_or(0xffff_ffff).to_be_bytes());
        e.extend([0u8; 16]);
        body.extend(tag(b"PCPT", &extra, &e));
    }
    let mut header = be(&[hot as u32]);
    header.extend(0u16.to_be_bytes());
    header.extend((list.len() as u16).to_be_bytes());
    header.extend(0xffff_ffffu32.to_be_bytes());
    tag(b"PCOB", &header, &body)
}

/// PCO2: the extended cue list (colours and comments) that Nexus 2 and later players read.
pub fn extended_cue_list_tag(cues: &[CuePoint], hot: bool) -> Vec<u8> {
    let list: Vec<&CuePoint> = cues.iter().filter(|c| (c.hot_cue > 0) == hot).collect();
    let mut body = Vec::new();
    for c in &list {
        // The hot cue number belongs to the entry header (len_header 0x10).
        let extra = be(&[c.hot_cue as u32]);
        let mut e = vec![if c.loop_end_ms.is_some() { 2 } else { 1 }, 0, 0x03, 0xe8];
        e.extend(c.time_ms.to_be_bytes());
        e.extend(c.loop_end_ms.unwrap_or(0xffff_ffff).to_be_bytes());
        let color = c.rgb.map(palette_color);
        // color_id (memory cues and loops only), then 7 bytes: 01 and six zeros.
        e.push(if c.hot_cue == 0 { color.map_or(0, |(code, _)| code) } else { 0 });
        e.extend([1, 0, 0, 0, 0, 0, 0]);
        e.extend([0, 0, 0, 0]); // loop numerator / denominator: not a quantised loop
        let comment = utf16be_nul(&c.comment);
        e.extend((comment.len() as u32).to_be_bytes());
        e.extend(comment);
        match color.filter(|_| c.hot_cue > 0) {
            Some((code, rgb)) => e.extend([code, rgb[0], rgb[1], rgb[2]]),
            None => e.extend([0, 0, 0, 0]),
        }
        e.extend([0u8; 20]);
        body.extend(tag(b"PCP2", &extra, &e));
    }
    let mut header = be(&[hot as u32]);
    header.extend((list.len() as u16).to_be_bytes());
    header.extend(0u16.to_be_bytes());
    tag(b"PCO2", &header, &body)
}

pub fn preview_tag(data: &[u8]) -> Vec<u8> {
    tag(b"PWAV", &be(&[data.len() as u32, 0x0001_0000]), data)
}

pub fn tiny_preview_tag(data: &[u8]) -> Vec<u8> {
    tag(b"PWV2", &be(&[data.len() as u32, 0x0001_0000]), data)
}

pub fn detail_tag(data: &[u8]) -> Vec<u8> {
    tag(b"PWV3", &be(&[1, data.len() as u32, 0x0096_0000]), data)
}

pub fn color_preview_tag(data: &[u8]) -> Vec<u8> {
    tag(b"PWV4", &be(&[6, (data.len() / 6) as u32, 0]), data)
}

pub fn color_detail_tag(data: &[u16]) -> Vec<u8> {
    let body: Vec<u8> = data.iter().flat_map(|v| v.to_be_bytes()).collect();
    tag(b"PWV5", &be(&[2, data.len() as u32, 0x0096_0305]), &body)
}

/// `ANLZ0000.DAT`, in rekordbox's section order (its VBR seek index is left out).
pub fn dat(t: &Track) -> Vec<u8> {
    let mut s = vec![path_tag(t.player_path), beat_grid_tag(t.beats)];
    if let Some(p) = &t.waveforms.preview {
        s.push(preview_tag(p));
    }
    if let Some(p) = &t.waveforms.tiny {
        s.push(tiny_preview_tag(p));
    }
    s.push(cue_list_tag(t.cues, true));
    s.push(cue_list_tag(t.cues, false));
    file(&s)
}

/// `ANLZ0000.EXT`, in rekordbox's section order.
pub fn ext(t: &Track) -> Vec<u8> {
    let mut s = vec![path_tag(t.player_path)];
    if let Some(d) = &t.waveforms.detail {
        s.push(detail_tag(d));
    }
    s.push(cue_list_tag(t.cues, true));
    s.push(cue_list_tag(t.cues, false));
    s.push(extended_cue_list_tag(t.cues, true));
    s.push(extended_cue_list_tag(t.cues, false));
    if let Some(d) = &t.waveforms.color_detail {
        s.push(color_detail_tag(d));
    }
    if let Some(d) = &t.waveforms.color_preview {
        s.push(color_preview_tag(d));
    }
    file(&s)
}

/// Where a track's analysis lives on the drive: `PIONEER/USBANLZ/P1A2/0BC34D5E`, from a hash of
/// its path. Players find it through the path stored in export.pdb, so any stable scheme works.
pub fn analysis_dir(player_path: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in player_path.to_lowercase().bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("PIONEER/USBANLZ/P{:03X}/{:08X}", h >> 20, h)
}

/// Beats from a Serato grid: every marker but the last says how many beats follow it until the
/// next one; the last carries the tempo until the end of the track. Markers sit on downbeats.
pub fn beats_from_serato(grid: &[GridMarker], duration_ms: u32) -> Vec<Beat> {
    let mut out = Vec::new();
    let mut count: u64 = 0;
    let mut push = |t: f64, bpm: f64, out: &mut Vec<Beat>| {
        if t >= 0.0 && t * 1000.0 < duration_ms as f64 {
            out.push(Beat { number: (count % 4) as u8 + 1, bpm, time_ms: (t * 1000.0).round() as u32 });
        }
        count += 1;
    };
    for (i, m) in grid.iter().enumerate() {
        match *m {
            GridMarker::Beats { position_s, beats_to_next } => {
                let next = match grid.get(i + 1) {
                    Some(GridMarker::Beats { position_s, .. }) | Some(GridMarker::Tempo { position_s, .. }) => *position_s,
                    None => break,
                };
                if beats_to_next == 0 {
                    continue;
                }
                let step = (next - position_s) as f64 / beats_to_next as f64;
                let bpm = if step > 0.0 { 60.0 / step } else { 0.0 };
                for n in 0..beats_to_next {
                    push(position_s as f64 + n as f64 * step, bpm, &mut out);
                }
            }
            GridMarker::Tempo { position_s, bpm } => {
                if bpm <= 0.0 {
                    break;
                }
                let step = 60.0 / bpm as f64;
                let mut t = position_s as f64;
                while t * 1000.0 < duration_ms as f64 {
                    push(t, bpm as f64, &mut out);
                    t += step;
                }
            }
        }
    }
    out
}

/// Beats from a grid Tornamesa found itself, from the start of the track to its end.
pub fn beats_from_analysis(grid: &crate::beats::Grid, duration_ms: u32) -> Vec<Beat> {
    if grid.bpm <= 0.0 {
        return Vec::new();
    }
    let step = 60.0 / grid.bpm;
    let before = (grid.first_bar_s / step).floor() as i64;
    (-before..)
        .map(|i| (i, ((grid.first_bar_s + i as f64 * step) * 1000.0).round().max(0.0) as u32))
        .take_while(|(_, ms)| *ms < duration_ms)
        .map(|(i, time_ms)| Beat { number: i.rem_euclid(4) as u8 + 1, bpm: grid.bpm, time_ms })
        .collect()
}

/// Beats from rekordbox TEMPO entries (each: start, tempo, beat number at the start).
pub fn beats_from_rekordbox(tempos: &[Tempo], duration_ms: u32) -> Vec<Beat> {
    let mut out = Vec::new();
    for (i, t) in tempos.iter().enumerate() {
        if t.bpm <= 0.0 {
            continue;
        }
        let end_s = tempos.get(i + 1).map_or(duration_ms as f64 / 1000.0, |n| n.start_s);
        let step = 60.0 / t.bpm;
        let mut n: u32 = 0;
        loop {
            let s = t.start_s + n as f64 * step;
            if s >= end_s - 1e-6 {
                break;
            }
            if s >= 0.0 {
                let number = ((t.beat.max(1) as u32 - 1 + n) % 4) as u8 + 1;
                out.push(Beat { number, bpm: t.bpm, time_ms: (s * 1000.0).round() as u32 });
            }
            n += 1;
        }
    }
    out
}

/// Serato hot cues become hot cues A-H with their colour and name; saved loops become memory loops.
pub fn cues_from_serato(cues: &[SeratoCue], loops: &[SeratoLoop]) -> Vec<CuePoint> {
    let mut out: Vec<CuePoint> = cues
        .iter()
        .filter(|c| c.index < 8)
        .map(|c| CuePoint { hot_cue: c.index + 1, time_ms: c.position_ms, loop_end_ms: None, rgb: Some(c.color), comment: c.name.clone() })
        .collect();
    out.extend(loops.iter().map(|l| CuePoint {
        hot_cue: 0,
        time_ms: l.start_ms,
        loop_end_ms: Some(l.end_ms),
        rgb: None,
        comment: l.name.clone(),
    }));
    out.sort_by_key(|c| (c.hot_cue == 0, c.hot_cue, c.time_ms));
    out
}

/// rekordbox marks: Num 0.. are hot cues A.., -1 memory cues; Type 4 is a loop.
pub fn cues_from_rekordbox(marks: &[Mark]) -> Vec<CuePoint> {
    let mut out: Vec<CuePoint> = marks
        .iter()
        .filter(|m| m.num < 8)
        .map(|m| CuePoint {
            hot_cue: if m.num >= 0 { m.num as u8 + 1 } else { 0 },
            time_ms: (m.start_s * 1000.0).round() as u32,
            loop_end_ms: if m.kind == 4 { m.end_s.map(|e| (e * 1000.0).round() as u32) } else { None },
            rgb: m.rgb,
            comment: m.name.clone(),
        })
        .collect();
    out.sort_by_key(|c| (c.hot_cue == 0, c.hot_cue, c.time_ms));
    out
}

/// A minimal reader, used to check written files and to compare with rekordbox's own.
pub fn sections(file: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let Some(lh) = file.get(4..8).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return out };
    let mut i = lh;
    while i + 12 <= file.len() {
        let total = u32::from_be_bytes([file[i + 8], file[i + 9], file[i + 10], file[i + 11]]) as usize;
        if total < 12 || i + total > file.len() {
            break;
        }
        out.push(([file[i], file[i + 1], file[i + 2], file[i + 3]], &file[i..i + total]));
        i += total;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    fn hot(n: u8, ms: u32) -> CuePoint {
        CuePoint { hot_cue: n, time_ms: ms, loop_end_ms: None, rgb: Some([0xcc, 0, 0]), comment: "Drop".into() }
    }

    #[test]
    fn the_file_header_matches_rekordbox() {
        let f = file(&[path_tag("/a.mp3")]);
        assert_eq!(&f[0..4], b"PMAI");
        assert_eq!(u32_at(&f, 4), 28);
        assert_eq!(u32_at(&f, 8) as usize, f.len());
        assert_eq!(&f[12..28], &[0, 0, 0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn the_path_is_utf16_with_a_trailing_nul() {
        let t = path_tag("/Música/a.mp3");
        assert_eq!(&t[0..4], b"PPTH");
        assert_eq!(u32_at(&t, 4), 16);
        assert_eq!(u32_at(&t, 12), 28); // 13 characters + NUL, 2 bytes each
        assert_eq!(&t[t.len() - 2..], &[0, 0]);
    }

    #[test]
    fn beat_grid_entries_are_eight_bytes() {
        let t = beat_grid_tag(&[Beat { number: 1, bpm: 124.0, time_ms: 25 }, Beat { number: 2, bpm: 124.0, time_ms: 509 }]);
        assert_eq!((u32_at(&t, 4), u32_at(&t, 8)), (24, 24 + 16));
        assert_eq!(u32_at(&t, 16), 0x0008_0000);
        assert_eq!(&t[24..32], &[0, 1, 0x30, 0x70, 0, 0, 0, 25]); // beat 1, 12400 centi-BPM, 25 ms
    }

    #[test]
    fn cue_lists_split_hot_and_memory_cues() {
        let cues = [hot(1, 1000), hot(3, 5000), CuePoint { hot_cue: 0, time_ms: 0, loop_end_ms: Some(4000), rgb: None, comment: String::new() }];
        let h = cue_list_tag(&cues, true);
        assert_eq!(u32_at(&h, 12), 1);
        assert_eq!(u16::from_be_bytes([h[18], h[19]]), 2);
        let first = &h[24..24 + 56];
        assert_eq!(&first[0..4], b"PCPT");
        assert_eq!((u32_at(first, 4), u32_at(first, 8)), (0x1c, 0x38));
        assert_eq!(u32_at(first, 12), 1); // hot cue A
        assert_eq!(&first[24..28], &[0xff, 0xff, 0, 1]); // order: first of two
        assert_eq!(first[28], 1); // a point
        assert_eq!(u32_at(first, 36), 0xffff_ffff); // no loop
        let m = cue_list_tag(&cues, false);
        let lp = &m[24..24 + 56];
        assert_eq!((lp[28], u32_at(lp, 36)), (2, 4000));
    }

    #[test]
    fn extended_cues_carry_colour_and_comment() {
        let x = extended_cue_list_tag(&[hot(2, 1500)], true);
        assert_eq!(&x[0..4], b"PCO2");
        assert_eq!(u16::from_be_bytes([x[16], x[17]]), 1);
        let e = &x[20..];
        assert_eq!(&e[0..4], b"PCP2");
        assert_eq!(u32_at(e, 4), 16);
        assert_eq!(u32_at(e, 8) as usize, e.len());
        assert_eq!(u32_at(e, 12), 2);
        assert_eq!(u32_at(e, 0x14), 1500);
        assert_eq!(u32_at(e, 0x28), 10); // "Drop" + NUL in UTF-16
        let color = &e[0x2c + 10..0x2c + 14];
        assert_eq!(color[0], 0x29); // nearest palette red to #cc0000 is #e02823
        assert_eq!(&color[1..], &[0xe0, 0x28, 0x23]);
    }

    #[test]
    fn serato_grid_counts_beats_across_markers_and_to_the_end() {
        let grid = [
            GridMarker::Beats { position_s: 0.5, beats_to_next: 4 },
            GridMarker::Tempo { position_s: 2.5, bpm: 120.0 },
        ];
        let b = beats_from_serato(&grid, 4_000);
        assert_eq!(b.iter().map(|x| x.time_ms).collect::<Vec<_>>(), vec![500, 1000, 1500, 2000, 2500, 3000, 3500]);
        assert_eq!(b.iter().map(|x| x.number).collect::<Vec<_>>(), vec![1, 2, 3, 4, 1, 2, 3]);
        assert!(b.iter().all(|x| (x.bpm - 120.0).abs() < 1e-6));
    }

    #[test]
    fn beats_before_the_track_starts_are_dropped_but_still_counted() {
        let b = beats_from_serato(&[GridMarker::Tempo { position_s: -0.5, bpm: 120.0 }], 1_600);
        assert_eq!(b.iter().map(|x| (x.number, x.time_ms)).collect::<Vec<_>>(), vec![(2, 0), (3, 500), (4, 1000), (1, 1500)]);
    }

    #[test]
    fn rekordbox_tempos_keep_their_bar_position() {
        let t = [Tempo { start_s: 0.1, bpm: 120.0, beat: 3 }, Tempo { start_s: 1.1, bpm: 60.0, beat: 1 }];
        let b = beats_from_rekordbox(&t, 3_200);
        assert_eq!(b.iter().map(|x| (x.number, x.time_ms)).collect::<Vec<_>>(), vec![(3, 100), (4, 600), (1, 1100), (2, 2100), (3, 3100)]);
    }

    #[test]
    fn serato_cues_become_hot_cues_and_loops_memory_loops() {
        let c = cues_from_serato(
            &[SeratoCue { index: 1, position_ms: 900, color: [0, 0, 0xff], name: "Vox".into() }],
            &[SeratoLoop { index: 0, start_ms: 100, end_ms: 200, name: String::new() }],
        );
        assert_eq!(c[0].hot_cue, 2);
        assert_eq!(c[1], CuePoint { hot_cue: 0, time_ms: 100, loop_end_ms: Some(200), rgb: None, comment: String::new() });
    }

    #[test]
    fn rekordbox_hot_cues_keep_their_colour() {
        let mark = Mark { name: "Drop".into(), kind: 0, start_s: 1.5, end_s: None, num: 0, rgb: Some([40, 226, 20]) };
        let c = cues_from_rekordbox(&[mark]);
        assert_eq!((c[0].hot_cue, c[0].time_ms, c[0].rgb), (1, 1500, Some([40, 226, 20])));
        assert_eq!(palette_color(c[0].rgb.unwrap()).1, [40, 226, 20], "a rekordbox palette colour stays exact");
    }

    #[test]
    fn analysis_folders_are_stable_and_shaped_like_rekordbox() {
        let a = analysis_dir("/Music/House/a.mp3");
        assert_eq!(a, analysis_dir("/MUSIC/House/A.mp3"));
        assert_ne!(a, analysis_dir("/Music/House/b.mp3"));
        assert!(a.starts_with("PIONEER/USBANLZ/P") && a.len() == "PIONEER/USBANLZ/P000/00000000".len());
    }

    #[test]
    fn written_files_read_back_section_by_section() {
        let beats = [Beat { number: 1, bpm: 128.0, time_ms: 0 }];
        let cues = [hot(1, 0)];
        let w = Waveforms { preview: Some(vec![5; 400]), tiny: Some(vec![3; 100]), ..Default::default() };
        let t = Track { player_path: "/Music/a.mp3", beats: &beats, cues: &cues, waveforms: &w };
        let names = |f: &[u8]| sections(f).iter().map(|(n, _)| String::from_utf8_lossy(n).to_string()).collect::<Vec<_>>();
        assert_eq!(names(&dat(&t)), ["PPTH", "PQTZ", "PWAV", "PWV2", "PCOB", "PCOB"]);
        assert_eq!(names(&ext(&t)), ["PPTH", "PCOB", "PCOB", "PCO2", "PCO2"]);
    }

    /// rekordcrate (an independent parser of rekordbox files) must read what we write. It decodes
    /// a single cue point's type as 0, while Deep Symmetry, pyrekordbox and Mixxx all document 1,
    /// so this check uses loops (type 2 everywhere); single points are covered by the tests above.
    #[test]
    fn rekordcrate_reads_our_grid_path_and_loops() {
        use binrw::BinRead;
        use rekordcrate::anlz::{Content, CueType, ANLZ};
        let beats = [Beat { number: 1, bpm: 128.0, time_ms: 10 }, Beat { number: 2, bpm: 128.0, time_ms: 479 }];
        let cues = [
            CuePoint { hot_cue: 2, time_ms: 2000, loop_end_ms: Some(3000), rgb: Some([0xcc, 0, 0]), comment: "Break".into() },
            CuePoint { hot_cue: 0, time_ms: 500, loop_end_ms: Some(900), rgb: Some([0, 0, 0xff]), comment: String::new() },
        ];
        let w = Waveforms { preview: Some(vec![7; 400]), tiny: Some(vec![2; 100]), detail: Some(vec![9; 300]), ..Default::default() };
        let t = Track { player_path: "/Music/a.mp3", beats: &beats, cues: &cues, waveforms: &w };
        let (mut grids, mut hot, mut memory) = (0, 0, 0);
        for bytes in [dat(&t), ext(&t)] {
            let parsed = ANLZ::read(&mut std::io::Cursor::new(&bytes)).expect("rekordcrate reads our file");
            for s in parsed.sections {
                match s.content {
                    Content::BeatGrid(g) => {
                        grids += 1;
                        assert_eq!((g.beats[1].beat_number, g.beats[1].tempo, g.beats[1].time), (2, 12800, 479));
                    }
                    Content::ExtendedCueList(l) if l.cues.iter().any(|c| c.hot_cue == 2) => {
                        hot += 1;
                        let c = &l.cues[0];
                        assert_eq!((c.cue_type == CueType::Loop, c.time, c.loop_time), (true, 2000, 3000));
                        assert_eq!(c.hot_cue_color_rgb, (0xe0, 0x28, 0x23));
                        assert_eq!(c.comment.to_string(), "Break");
                    }
                    Content::ExtendedCueList(l) if !l.cues.is_empty() => {
                        memory += 1;
                        assert_eq!((l.cues[0].hot_cue, l.cues[0].loop_time), (0, 900));
                    }
                    Content::Path(p) => assert_eq!(p.path.to_string(), "/Music/a.mp3"),
                    _ => {}
                }
            }
        }
        assert_eq!((grids, hot, memory), (1, 1, 1));
    }

    /// Rebuilds each section of real rekordbox files from its own data and compares bytes.
    /// Run with TORNAMESA_ANLZ_ORACLE=<folder with ANLZ0000.DAT/.EXT files> (for example
    /// rekordcrate's demo export or rekordbox's local analysis folder); skipped otherwise.
    #[test]
    fn rebuilt_sections_match_rekordbox_byte_for_byte() {
        let Ok(dir) = std::env::var("TORNAMESA_ANLZ_ORACLE") else { return };
        let (mut files, mut checked) = (0, 0);
        for entry in walkdir::WalkDir::new(dir).into_iter().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !(name.ends_with(".DAT") || name.ends_with(".EXT")) || !name.starts_with("ANLZ") {
                continue;
            }
            let bytes = std::fs::read(entry.path()).unwrap();
            files += 1;
            let secs = sections(&bytes);
            let rebuilt: Vec<Vec<u8>> = secs.iter().map(|(n, s)| rebuild(n, s).unwrap_or_else(|| s.to_vec())).collect();
            assert_eq!(file(&rebuilt), bytes, "file header or sections differ in {}", entry.path().display());
            for (n, s) in &secs {
                if let Some(r) = rebuild(n, s) {
                    assert_eq!(&r[..], *s, "{} differs in {}", String::from_utf8_lossy(n), entry.path().display());
                    checked += 1;
                }
            }
        }
        eprintln!("oracle: {files} files, {checked} sections rebuilt byte for byte");
        assert!(files > 0);
    }

    /// Parse a section with knowledge of its layout and write it again with our writer.
    fn rebuild(name: &[u8; 4], s: &[u8]) -> Option<Vec<u8>> {
        let lh = u32_at(s, 4) as usize;
        let body = &s[lh..];
        match name {
            b"PPTH" => {
                let units: Vec<u16> = body.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                let path = String::from_utf16(&units[..units.len() - 1]).ok()?;
                Some(path_tag(&path))
            }
            b"PQTZ" => {
                let beats: Vec<Beat> = body
                    .chunks_exact(8)
                    .map(|e| Beat {
                        number: u16::from_be_bytes([e[0], e[1]]) as u8,
                        bpm: u16::from_be_bytes([e[2], e[3]]) as f64 / 100.0,
                        time_ms: u32_at(e, 4),
                    })
                    .collect();
                Some(beat_grid_tag(&beats))
            }
            b"PWAV" => Some(preview_tag(body)),
            b"PWV2" => Some(tiny_preview_tag(body)),
            b"PWV3" => Some(detail_tag(body)),
            b"PWV4" => Some(color_preview_tag(body)),
            b"PWV5" => Some(color_detail_tag(&body.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>())),
            b"PCOB" if body.is_empty() => Some(cue_list_tag(&[], u32_at(s, 12) == 1)),
            b"PCO2" if body.is_empty() => Some(extended_cue_list_tag(&[], u32_at(s, 12) == 1)),
            _ => None,
        }
    }
}
