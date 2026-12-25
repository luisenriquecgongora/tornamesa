//! Read-only Serato DJ data: the drive's library (`_Serato_/database V2`), its crates
//! (`_Serato_/Subcrates/*.crate`) and the cue points, loops and beat grid Serato keeps in each
//! music file's tags ("Serato Markers2", "Serato BeatGrid", "Serato Autotags" GEOB frames).
//!
//! Format notes follow the community reverse-engineering in Holzhaus/serato-tags (MIT) and
//! docs/RESEARCH.md. Nothing here ever writes a file.

use base64::Engine;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cue {
    pub index: u8,
    pub position_ms: u32,
    pub color: [u8; 3],
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Loop {
    pub index: u8,
    pub start_ms: u32,
    pub end_ms: u32,
    pub name: String,
}

/// One beat grid marker: every marker but the last says how many beats follow it until the next
/// marker; the last one carries the tempo from there on.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GridMarker {
    Beats { position_s: f32, beats_to_next: u32 },
    Tempo { position_s: f32, bpm: f32 },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Markers {
    pub cues: Vec<Cue>,
    pub loops: Vec<Loop>,
    pub color: Option<[u8; 3]>,
    pub bpm_locked: bool,
}

/// Serato's tag-length-value fields: 4-byte ASCII tag, 4-byte big-endian length, data.
fn fields(buf: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 8 <= buf.len() {
        let tag = &buf[i..i + 4];
        let len = u32::from_be_bytes([buf[i + 4], buf[i + 5], buf[i + 6], buf[i + 7]]) as usize;
        let end = (i + 8).saturating_add(len).min(buf.len());
        out.push((tag, &buf[i + 8..end]));
        i = end;
    }
    out
}

fn utf16be(b: &[u8]) -> String {
    let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units).trim_end_matches('\0').to_string()
}

/// A path as Serato stores it on an external drive: relative to the drive root, no drive letter.
/// Normalised to lower case with forward slashes so it can be matched against files we find.
pub fn path_key(p: &str) -> String {
    let p = p.replace('\\', "/");
    let p = match p.find(':') {
        Some(1) => p[2..].to_string(),
        _ => p,
    };
    p.trim_start_matches('/').to_lowercase()
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryTrack {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    /// Length in seconds.
    pub length: Option<f64>,
    pub year: Option<i32>,
    /// When Serato first saw the song, in seconds since 1970.
    pub added: Option<i64>,
    pub missing: bool,
}

/// Tracks of a `database V2` file, keyed by [`path_key`].
pub fn parse_database(buf: &[u8]) -> HashMap<String, LibraryTrack> {
    let mut out = HashMap::new();
    for (tag, data) in fields(buf) {
        if tag != b"otrk" {
            continue;
        }
        let mut t = LibraryTrack::default();
        for (f, v) in fields(data) {
            match f {
                b"pfil" => t.path = utf16be(v),
                b"tsng" => t.title = utf16be(v),
                b"tart" => t.artist = utf16be(v),
                b"talb" => t.album = utf16be(v),
                b"tgen" => t.genre = utf16be(v),
                b"tbpm" => t.bpm = utf16be(v).trim().parse::<f64>().ok().filter(|b| *b > 0.0),
                b"tkey" => t.key = Some(utf16be(v)).filter(|k| !k.trim().is_empty()),
                b"tlen" => t.length = length(&utf16be(v)),
                b"ttyr" => t.year = year(&utf16be(v)),
                b"uadd" => t.added = <[u8; 4]>::try_from(v).ok().map(|b| u32::from_be_bytes(b) as i64).filter(|s| *s > 0),
                b"bmis" => t.missing = v.first() == Some(&1),
                _ => {}
            }
        }
        if !t.path.is_empty() {
            out.insert(path_key(&t.path), t);
        }
    }
    out
}

/// The year at the start of a date such as "2021" or "2021-05-01".
pub fn year(text: &str) -> Option<i32> {
    text.trim().get(..4)?.parse().ok().filter(|y| (1900..2100).contains(y))
}

/// A `database V2` or `.crate` file with its songs at new places: `to` goes from [`path_key`] to the new
/// path. Everything else stays as it is. `None` when the file is not built the way we know.
pub fn repoint(buf: &[u8], field: &[u8; 4], to: &HashMap<String, &str>) -> Option<Vec<u8>> {
    fn put(out: &mut Vec<u8>, tag: &[u8], data: &[u8]) {
        out.extend_from_slice(tag);
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(data);
    }
    // Putting the pieces back unchanged has to give the same file.
    let whole = |b: &[u8]| {
        let mut again = Vec::with_capacity(b.len());
        fields(b).iter().for_each(|(t, d)| put(&mut again, t, d));
        again == b
    };
    if !whole(buf) {
        return None;
    }
    let mut out = Vec::with_capacity(buf.len());
    for (tag, data) in fields(buf) {
        if tag != b"otrk" {
            put(&mut out, tag, data);
            continue;
        }
        if !whole(data) {
            return None;
        }
        let mut track = Vec::with_capacity(data.len());
        for (t, d) in fields(data) {
            let old = if t == field { utf16be(d) } else { String::new() };
            match to.get(&path_key(&old)).filter(|_| !old.is_empty()) {
                Some(new) => {
                    // Some versions write a drive letter or a slash first: keep it.
                    let start = old.len() - old.trim_start_matches(|c: char| c == '/' || c == '\\').len();
                    let start = if old.as_bytes().get(1) == Some(&b':') { 3.min(old.len()) } else { start };
                    let path = format!("{}{new}", &old[..start]);
                    put(&mut track, t, &path.encode_utf16().flat_map(u16::to_be_bytes).collect::<Vec<_>>());
                }
                None => put(&mut track, t, d),
            }
        }
        put(&mut out, tag, &track);
    }
    Some(out)
}

/// Serato writes lengths as "04:12.34".
fn length(text: &str) -> Option<f64> {
    text.trim().split(':').try_fold(0.0, |sum, part| part.parse::<f64>().ok().map(|n| sum * 60.0 + n)).filter(|s| *s > 0.0)
}

/// Track paths in a `.crate` file, in crate order.
pub fn parse_crate(buf: &[u8]) -> Vec<String> {
    fields(buf)
        .into_iter()
        .filter(|(tag, _)| *tag == b"otrk")
        .flat_map(|(_, data)| fields(data).into_iter().filter(|(f, _)| *f == b"ptrk").map(|(_, v)| utf16be(v)))
        .collect()
}

/// A crate's display name from its file name: `House%%Deep.crate` is "House / Deep".
pub fn crate_name(file_stem: &str) -> String {
    file_stem.split("%%").collect::<Vec<_>>().join(" / ")
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crate {
    pub name: String,
    pub tracks: Vec<String>,
}

/// Everything Serato keeps in a drive's `_Serato_` folder. Missing or unreadable files give an
/// empty library rather than an error: a drive without Serato is normal (Automatic mode).
#[derive(Debug, Default)]
pub struct Library {
    pub tracks: HashMap<String, LibraryTrack>,
    pub crates: Vec<Crate>,
}

pub fn read_library(drive_root: &Path) -> Library {
    let dir = drive_root.join("_Serato_");
    let tracks = std::fs::read(dir.join("database V2")).map(|b| parse_database(&b)).unwrap_or_default();
    let mut crates = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir.join("Subcrates")) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("crate") {
                continue;
            }
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            if let Ok(b) = std::fs::read(&p) {
                crates.push(Crate { name: crate_name(&stem), tracks: parse_crate(&b) });
            }
        }
    }
    crates.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Library { tracks, crates }
}

/// Serato writes Markers2 as base64 with line breaks, a trailing NUL and sometimes a missing or
/// broken final padding group.
fn decode_markers2_base64(text: &[u8]) -> Option<Vec<u8>> {
    let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
    let mut s: Vec<u8> = text[..end].iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
    match s.len() % 4 {
        1 => s.extend_from_slice(b"A=="),
        2 => s.extend_from_slice(b"=="),
        3 => s.push(b'='),
        _ => {}
    }
    base64::engine::general_purpose::STANDARD.decode(&s).ok()
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|x| *x == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).to_string()
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// The "Serato Markers2" GEOB frame body.
pub fn parse_markers2(geob: &[u8]) -> Markers {
    let mut m = Markers::default();
    let Some(raw) = geob.get(2..).and_then(decode_markers2_base64) else { return m };
    let mut i = 2; // decoded payload starts with its own 0x01 0x01 version
    while i < raw.len() {
        let name_end = match raw[i..].iter().position(|b| *b == 0) {
            Some(n) => i + n,
            None => break,
        };
        let name = &raw[i..name_end];
        if name.is_empty() {
            break;
        }
        let Some(len) = be32(&raw, name_end + 1) else { break };
        let start = name_end + 5;
        let Some(d) = raw.get(start..start + len as usize) else { break };
        match name {
            b"CUE" if d.len() >= 13 => m.cues.push(Cue {
                index: d[1],
                position_ms: be32(d, 2).unwrap_or(0),
                color: [d[7], d[8], d[9]],
                name: cstr(&d[12..]),
            }),
            b"LOOP" if d.len() >= 21 => m.loops.push(Loop {
                index: d[1],
                start_ms: be32(d, 2).unwrap_or(0),
                end_ms: be32(d, 6).unwrap_or(0),
                name: cstr(&d[20..]),
            }),
            b"COLOR" if d.len() >= 4 => m.color = Some([d[1], d[2], d[3]]),
            b"BPMLOCK" => m.bpm_locked = d.first() == Some(&1),
            _ => {}
        }
        i = start + len as usize;
    }
    m
}

/// The "Serato BeatGrid" GEOB frame body.
pub fn parse_beatgrid(geob: &[u8]) -> Vec<GridMarker> {
    let Some(count) = be32(geob, 2) else { return vec![] };
    let mut out = Vec::new();
    for n in 0..count as usize {
        let at = 6 + n * 8;
        let (Some(pos), Some(val)) = (be32(geob, at), be32(geob, at + 4)) else { break };
        let position_s = f32::from_bits(pos);
        out.push(if n + 1 == count as usize {
            GridMarker::Tempo { position_s, bpm: f32::from_bits(val) }
        } else {
            GridMarker::Beats { position_s, beats_to_next: val }
        });
    }
    out
}

/// BPM from the "Serato Autotags" GEOB frame body (ASCII strings: bpm, auto gain, gain dB).
pub fn parse_autotags_bpm(geob: &[u8]) -> Option<f64> {
    let body = geob.get(2..)?;
    cstr(body).trim().parse::<f64>().ok().filter(|b| *b > 0.0)
}

/// Serato data found in one file's tags.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTags {
    pub markers: Markers,
    pub grid: Vec<GridMarker>,
    /// Serato's BPM, or the plain tag's when Serato has none.
    pub bpm: Option<f64>,
    /// BPM and key from the plain TBPM and TKEY tags, which shops and many programs write.
    pub plain_bpm: Option<f64>,
    pub key: Option<String>,
}

impl FileTags {
    /// Without Serato (Automatic mode) only the plain tags count.
    pub fn for_mode(self, use_serato: bool) -> Self {
        if use_serato {
            self
        } else {
            FileTags { bpm: self.plain_bpm, plain_bpm: self.plain_bpm, key: self.key, ..Default::default() }
        }
    }
}

/// Reads Serato GEOB frames (and plain BPM/key frames) from an ID3 tag. MP3 keeps the tag at
/// the start; WAV and AIFF keep it in an `id3 ` chunk. Files without a tag give empty tags.
pub fn read_file_tags(path: &Path) -> FileTags {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    // id3 finds the tag itself: at the start of an MP3, in the `id3 ` chunk of WAV and AIFF.
    if !matches!(ext.as_str(), "mp3" | "wav" | "aif" | "aiff") {
        return FileTags::default();
    }
    let tag = id3::Tag::read_from_path(path);
    let Ok(tag) = tag else { return FileTags::default() };
    let mut t = FileTags::default();
    for obj in tag.encapsulated_objects() {
        match obj.description.as_str() {
            "Serato Markers2" => t.markers = parse_markers2(&obj.data),
            "Serato BeatGrid" => t.grid = parse_beatgrid(&obj.data),
            "Serato Autotags" => t.bpm = t.bpm.or(parse_autotags_bpm(&obj.data)),
            _ => {}
        }
    }
    use id3::TagLike;
    t.plain_bpm = tag.get("TBPM").and_then(|f| f.content().text()).and_then(|s| s.trim().parse().ok()).filter(|b: &f64| *b > 0.0);
    t.bpm = t.bpm.or(t.plain_bpm);
    t.key = tag.get("TKEY").and_then(|f| f.content().text()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    t
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn field(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut v = tag.to_vec();
        v.extend_from_slice(&(data.len() as u32).to_be_bytes());
        v.extend_from_slice(data);
        v
    }

    fn u16be(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(|u| u.to_be_bytes()).collect()
    }

    pub fn database_with(path: &str, bpm: &str, key: &str) -> Vec<u8> {
        let mut trk = field(b"pfil", &u16be(path));
        trk.extend(field(b"tsng", &u16be("Song")));
        trk.extend(field(b"tbpm", &u16be(bpm)));
        trk.extend(field(b"tkey", &u16be(key)));
        trk.extend(field(b"bmis", &[0]));
        let mut db = field(b"vrsn", &u16be("2.0/Serato Scratch LIVE Database"));
        db.extend(field(b"otrk", &trk));
        db
    }

    pub fn crate_with(paths: &[&str]) -> Vec<u8> {
        let mut c = field(b"vrsn", &u16be("1.0/Serato ScratchLive Crate"));
        paths.iter().for_each(|p| c.extend(field(b"otrk", &field(b"ptrk", &u16be(p)))));
        c
    }

    #[test]
    fn songs_are_repointed_and_nothing_else_changes() {
        let to = HashMap::from([("music/a.mp3".to_string(), "Music/Łódź/A.mp3")]);
        let old = crate_with(&["Music/A.mp3", "F:\\Music\\a.mp3", "/Music/A.mp3", "Music/B.mp3"]);
        let new = repoint(&old, b"ptrk", &to).unwrap();
        assert_eq!(parse_crate(&new), ["Music/Łódź/A.mp3", "F:\\Music/Łódź/A.mp3", "/Music/Łódź/A.mp3", "Music/B.mp3"]);
        assert_eq!(repoint(&old, b"ptrk", &HashMap::new()).unwrap(), old);
        assert_eq!(repoint(&old[..old.len() - 3], b"ptrk", &to), None, "a damaged file is left alone");
        let db = parse_database(&repoint(&database_with("Music/A.mp3", "124.00", "8A"), b"pfil", &to).unwrap());
        assert_eq!(db["music/łódź/a.mp3"].bpm, Some(124.0));
    }

    /// `TORNAMESA_SERATO_CHECK=<_Serato_ folder> cargo test real_serato -- --nocapture`. Only reads.
    #[test]
    fn real_serato_files_are_understood() {
        let Some(dir) = std::env::var_os("TORNAMESA_SERATO_CHECK").map(std::path::PathBuf::from) else { return };
        let db = std::fs::read(dir.join("database V2")).unwrap();
        assert!(repoint(&db, b"pfil", &HashMap::new()) == Some(db.clone()), "database");
        let mut n = 0;
        for e in std::fs::read_dir(dir.join("Subcrates")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "crate")) {
            let c = std::fs::read(e.path()).unwrap();
            assert!(repoint(&c, b"ptrk", &HashMap::new()) == Some(c.clone()), "{:?}", e.path());
            n += 1;
        }
        println!("{} songs and {n} crates come out the same", parse_database(&db).len());
    }

    #[test]
    fn the_database_gives_bpm_and_key_by_drive_relative_path() {
        let db = parse_database(&database_with("Music/House/Song.mp3", "124.00", "8A"));
        let t = &db["music/house/song.mp3"];
        assert_eq!(t.bpm, Some(124.0));
        assert_eq!(t.key.as_deref(), Some("8A"));
        assert!(!t.missing);
        assert_eq!((length("04:12.50"), length("1:00:00"), length("")), (Some(252.5), Some(3600.0), None));
    }

    #[test]
    fn crates_list_their_tracks_and_nested_names_read_well() {
        let mut c = field(b"vrsn", &u16be("1.0/Serato ScratchLive Crate"));
        c.extend(field(b"otrk", &field(b"ptrk", &u16be("Music/A.mp3"))));
        c.extend(field(b"otrk", &field(b"ptrk", &u16be("Music/B.wav"))));
        assert_eq!(parse_crate(&c), vec!["Music/A.mp3", "Music/B.wav"]);
        assert_eq!(crate_name("House%%Deep"), "House / Deep");
    }

    #[test]
    fn paths_match_with_or_without_a_drive_letter() {
        assert_eq!(path_key("F:\\Music\\A.MP3"), "music/a.mp3");
        assert_eq!(path_key("/Music/A.mp3"), "music/a.mp3");
        assert_eq!(path_key("Music/A.mp3"), "music/a.mp3");
    }

    pub fn markers2_geob() -> Vec<u8> {
        // Payload: version, a red cue 2 at 1.5 s named "Drop", a loop, a track colour.
        let mut p = vec![1u8, 1];
        let mut cue = vec![0u8, 2];
        cue.extend(1500u32.to_be_bytes());
        cue.extend([0, 0xcc, 0, 0, 0, 0]);
        cue.extend(b"Drop\0");
        p.extend(b"CUE\0");
        p.extend((cue.len() as u32).to_be_bytes());
        p.extend(&cue);
        let mut lp = vec![0u8, 0];
        lp.extend(2000u32.to_be_bytes());
        lp.extend(4000u32.to_be_bytes());
        lp.extend([0xff, 0xff, 0xff, 0xff, 0, 0x27, 0xaa, 0xe1, 0, 0]);
        lp.extend(b"\0");
        p.extend(b"LOOP\0");
        p.extend((lp.len() as u32).to_be_bytes());
        p.extend(&lp);
        p.extend(b"COLOR\0");
        p.extend(4u32.to_be_bytes());
        p.extend([0, 0xff, 0x99, 0xff]);
        p.push(0);
        let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(&p);
        let mut geob = vec![1u8, 1];
        // Serato wraps the text every 72 characters.
        for (n, ch) in b64.as_bytes().chunks(72).enumerate() {
            if n > 0 {
                geob.push(b'\n');
            }
            geob.extend_from_slice(ch);
        }
        geob.push(0);
        geob
    }

    #[test]
    fn markers2_gives_cues_loops_and_colour() {
        let m = parse_markers2(&markers2_geob());
        assert_eq!(m.cues, vec![Cue { index: 2, position_ms: 1500, color: [0xcc, 0, 0], name: "Drop".into() }]);
        assert_eq!(m.loops, vec![Loop { index: 0, start_ms: 2000, end_ms: 4000, name: String::new() }]);
        assert_eq!(m.color, Some([0xff, 0x99, 0xff]));
    }

    #[test]
    fn broken_markers2_gives_nothing_rather_than_failing() {
        assert_eq!(parse_markers2(b"\x01\x01!!!"), Markers::default());
        assert_eq!(parse_markers2(b""), Markers::default());
    }

    pub fn beatgrid_geob(bpm: f32) -> Vec<u8> {
        let mut g = vec![1u8, 0];
        g.extend(2u32.to_be_bytes());
        g.extend(0.05f32.to_bits().to_be_bytes());
        g.extend(64u32.to_be_bytes());
        g.extend(30.05f32.to_bits().to_be_bytes());
        g.extend(bpm.to_bits().to_be_bytes());
        g.push(0);
        g
    }

    #[test]
    fn the_beat_grid_ends_with_its_tempo() {
        let g = parse_beatgrid(&beatgrid_geob(128.0));
        assert_eq!(g.len(), 2);
        assert_eq!(g[0], GridMarker::Beats { position_s: 0.05, beats_to_next: 64 });
        assert_eq!(g[1], GridMarker::Tempo { position_s: 30.05, bpm: 128.0 });
    }

    #[test]
    fn autotags_give_the_bpm() {
        assert_eq!(parse_autotags_bpm(b"\x01\x01126.00\x00-3.257\x000.000\x00"), Some(126.0));
        assert_eq!(parse_autotags_bpm(b"\x01\x01"), None);
    }
}
