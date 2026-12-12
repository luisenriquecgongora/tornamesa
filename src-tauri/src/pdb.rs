//! Writes the players' track database, `PIONEER/rekordbox/export.pdb` (and `exportExt.pdb`):
//! DeviceSQL pages of 4096 bytes holding tracks, artists, albums, genres, labels, keys, colours,
//! playlists and the browse menu. Layout follows Deep Symmetry's notes and rekordbox's own files;
//! the tests rebuild rekordbox's empty export and have rekordcrate read what we write.

use crate::pdb_defaults as defaults;

pub const PAGE: usize = 4096;
const PAGE_HEADER: usize = 0x28;
/// A data page holds the heap, then the row index growing back from the end.
const PAGE_ROOM: usize = PAGE - PAGE_HEADER;

/// rekordbox's track file types.
pub fn file_type(ext: &str) -> u16 {
    match ext.to_ascii_lowercase().as_str() {
        "mp3" => 0x01,
        "m4a" | "aac" | "mp4" => 0x04,
        "flac" => 0x05,
        "wav" => 0x0b,
        "aif" | "aiff" => 0x0c,
        _ => 0,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub id: u32,
    pub title: String,
    pub artist_id: u32,
    pub album_id: u32,
    pub genre_id: u32,
    pub label_id: u32,
    pub key_id: u32,
    /// The file as the player sees it, from the drive root: `/Music/House/song.mp3`.
    pub file_path: String,
    pub file_size: u32,
    pub file_type: u16,
    pub sample_rate: u32,
    pub sample_depth: u16,
    pub bitrate: u32,
    pub duration_s: u16,
    /// Beats per minute times 100.
    pub tempo: u32,
    pub year: u16,
    pub track_number: u32,
    pub comment: String,
    /// Where the analysis lives: `/PIONEER/USBANLZ/P123/0000ABCD/ANLZ0000.DAT`.
    pub analyze_path: String,
    /// `YYYY-MM-DD`.
    pub analyze_date: String,
    pub date_added: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Album {
    pub id: u32,
    pub name: String,
    pub artist_id: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistNode {
    pub id: u32,
    /// 0 for the top level.
    pub parent_id: u32,
    pub name: String,
    pub is_folder: bool,
    /// Position among its siblings.
    pub sort_order: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Library {
    pub tracks: Vec<Track>,
    pub artists: Vec<(u32, String)>,
    pub albums: Vec<Album>,
    pub genres: Vec<(u32, String)>,
    pub labels: Vec<(u32, String)>,
    pub keys: Vec<(u32, String)>,
    pub playlists: Vec<PlaylistNode>,
    /// (playlist id, track ids in order).
    pub entries: Vec<(u32, Vec<u32>)>,
}

/// DeviceSQL string: short ASCII, long ASCII, or long UTF-16LE.
pub fn string(s: &str) -> Vec<u8> {
    if s.is_ascii() && s.len() <= 126 {
        let mut v = vec![(((s.len() + 1) << 1) | 1) as u8];
        v.extend(s.as_bytes());
        v
    } else if s.is_ascii() {
        let mut v = vec![0x40];
        v.extend(((s.len() + 4) as u16).to_le_bytes());
        v.push(0);
        v.extend(s.as_bytes());
        v
    } else {
        let units: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut v = vec![0x90];
        v.extend(((units.len() + 4) as u16).to_le_bytes());
        v.push(0);
        v.extend(units);
        v
    }
}

/// Strings longer than this are cut so a row always fits a page (rekordbox limits fields too).
fn clip(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn pad4(mut v: Vec<u8>) -> Vec<u8> {
    v.resize(v.len().div_ceil(4) * 4, 0);
    v
}

fn index_shift(row_in_page: usize) -> [u8; 2] {
    ((row_in_page as u16).wrapping_mul(0x20)).to_le_bytes()
}

/// A row is built once it knows its position on the page (some rows store it).
type RowFn = Box<dyn Fn(usize) -> Vec<u8>>;

fn fixed(bytes: Vec<u8>) -> RowFn {
    Box::new(move |_| bytes.clone())
}

fn hex_rows(rows: &[&str]) -> Vec<RowFn> {
    rows.iter()
        .map(|h| fixed((0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).expect("valid hex")).collect()))
        .collect()
}

fn id_name_row(id: u32, name: &str) -> RowFn {
    let mut v = id.to_le_bytes().to_vec();
    v.extend(string(&clip(name, 250)));
    fixed(pad4(v))
}

fn artist_row(id: u32, name: &str) -> RowFn {
    let name = string(&clip(name, 250));
    Box::new(move |i| {
        let far = name.len() > 200;
        let mut v = (if far { 0x64u16 } else { 0x60 }).to_le_bytes().to_vec();
        v.extend(index_shift(i));
        v.extend(id.to_le_bytes());
        if far {
            v.extend([0x03, 0x00, 0x0c, 0x00]);
        } else {
            v.extend([0x03, 0x0a]);
        }
        v.extend(&name);
        pad4(v)
    })
}

fn album_row(a: &Album) -> RowFn {
    let (id, artist) = (a.id, a.artist_id);
    let name = string(&clip(&a.name, 250));
    Box::new(move |i| {
        let far = name.len() > 200;
        let mut v = (if far { 0x84u16 } else { 0x80 }).to_le_bytes().to_vec();
        v.extend(index_shift(i));
        v.extend(0u32.to_le_bytes());
        v.extend(artist.to_le_bytes());
        v.extend(id.to_le_bytes());
        v.extend(0u32.to_le_bytes());
        if far {
            v.extend([0x03, 0x00, 0x18, 0x00]);
        } else {
            v.extend([0x03, 0x16]);
        }
        v.extend(&name);
        pad4(v)
    })
}

fn key_row(id: u32, name: &str) -> RowFn {
    let mut v = id.to_le_bytes().to_vec();
    v.extend(id.to_le_bytes());
    v.extend(string(name));
    fixed(pad4(v))
}

fn playlist_row(p: &PlaylistNode) -> RowFn {
    let mut v = p.parent_id.to_le_bytes().to_vec();
    v.extend(0u32.to_le_bytes());
    v.extend(p.sort_order.to_le_bytes());
    v.extend(p.id.to_le_bytes());
    v.extend((p.is_folder as u32).to_le_bytes());
    v.extend(string(&clip(&p.name, 250)));
    fixed(pad4(v))
}

fn entry_row(index: u32, track: u32, playlist: u32) -> RowFn {
    let mut v = index.to_le_bytes().to_vec();
    v.extend(track.to_le_bytes());
    v.extend(playlist.to_le_bytes());
    fixed(v)
}

/// A stable 32-bit value per path for the track row's unknown field at 0x14 (rekordbox's values
/// look like hashes; players are not known to read it).
fn path_hash(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193))
}

fn track_row(t: &Track) -> RowFn {
    let t = t.clone();
    Box::new(move |i| {
        let filename = t.file_path.rsplit('/').next().unwrap_or_default().to_string();
        let mut v = 0x24u16.to_le_bytes().to_vec();
        v.extend(index_shift(i));
        v.extend(0x000c_0700u32.to_le_bytes());
        v.extend(t.sample_rate.to_le_bytes());
        v.extend(0u32.to_le_bytes()); // composer
        v.extend(t.file_size.to_le_bytes());
        v.extend(path_hash(&t.file_path).to_le_bytes());
        v.extend([0x80, 0xfa, 0xe7, 0x05]); // two u16 seen as constants in rekordbox exports
        v.extend(0u32.to_le_bytes()); // artwork
        v.extend(t.key_id.to_le_bytes());
        v.extend(0u32.to_le_bytes()); // original artist
        v.extend(t.label_id.to_le_bytes());
        v.extend(0u32.to_le_bytes()); // remixer
        v.extend(t.bitrate.to_le_bytes());
        v.extend(t.track_number.to_le_bytes());
        v.extend(t.tempo.to_le_bytes());
        v.extend(t.genre_id.to_le_bytes());
        v.extend(t.album_id.to_le_bytes());
        v.extend(t.artist_id.to_le_bytes());
        v.extend(t.id.to_le_bytes());
        v.extend(0u16.to_le_bytes()); // disc
        v.extend(0u16.to_le_bytes()); // play count
        v.extend(t.year.to_le_bytes());
        v.extend(t.sample_depth.to_le_bytes());
        v.extend(t.duration_s.to_le_bytes());
        v.extend(0x29u16.to_le_bytes());
        v.extend([0, 0]); // colour, rating
        v.extend(t.file_type.to_le_bytes());
        v.extend(3u16.to_le_bytes());
        debug_assert_eq!(v.len(), 0x5e);
        let strings: [String; 21] = [
            String::new(), // isrc
            String::new(), // lyricist
            "3".into(),    // seen in rekordbox exports; unknown meaning
            "3".into(),
            String::new(),
            String::new(), // message
            String::new(), // kuvo / publish track info
            "ON".into(),   // autoload hot cues
            String::new(),
            String::new(),
            t.date_added.clone(),
            String::new(), // release date
            String::new(), // mix name
            String::new(),
            t.analyze_path.clone(),
            t.analyze_date.clone(),
            clip(&t.comment, 200),
            clip(&t.title, 250),
            String::new(),
            clip(&filename, 250),
            t.file_path.clone(),
        ];
        let mut offsets = Vec::new();
        let mut heap = Vec::new();
        let base = 0x5e + 21 * 2;
        for s in &strings {
            offsets.extend(((base + heap.len()) as u16).to_le_bytes());
            heap.extend(string(s));
        }
        v.extend(offsets);
        v.extend(heap);
        let mut v = pad4(v);
        v.extend([0u8; 52]); // rekordbox leaves this room after every track row
        v
    })
}

/// Bytes the row index needs for `n` rows: 2 per row plus 4 per group of 16.
fn index_size(n: usize) -> usize {
    2 * n + 4 * n.div_ceil(16)
}

struct DataPage {
    rows: Vec<Vec<u8>>,
}

fn paginate(rows: Vec<RowFn>) -> Vec<DataPage> {
    let mut pages: Vec<DataPage> = Vec::new();
    let mut cur: Vec<Vec<u8>> = Vec::new();
    let mut used = 0;
    for r in rows {
        let mut row = r(cur.len());
        if used + row.len() + index_size(cur.len() + 1) > PAGE_ROOM && !cur.is_empty() {
            pages.push(DataPage { rows: std::mem::take(&mut cur) });
            used = 0;
            row = r(0);
        }
        used += row.len();
        cur.push(row);
    }
    if !cur.is_empty() {
        pages.push(DataPage { rows: cur });
    }
    pages
}

fn u32le(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}
fn u16le(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

fn data_page(index: u32, kind: u32, next: u32, seq: u32, page: &DataPage) -> Vec<u8> {
    let mut b = vec![0u8; PAGE];
    u32le(&mut b, 0x04, index);
    u32le(&mut b, 0x08, kind);
    u32le(&mut b, 0x0c, next);
    u32le(&mut b, 0x10, seq);
    let n = page.rows.len();
    let packed = (n as u32) | (n as u32) << 13; // row offsets (13 bits), rows present (11 bits)
    b[0x18..0x1b].copy_from_slice(&packed.to_le_bytes()[..3]);
    b[0x1b] = 0x24;
    let used: usize = page.rows.iter().map(Vec::len).sum();
    u16le(&mut b, 0x1c, (PAGE_ROOM - used - index_size(n)) as u16);
    u16le(&mut b, 0x1e, used as u16);
    u16le(&mut b, 0x20, n as u16); // rows written in the last transaction
    let mut at = PAGE_HEADER;
    for (i, row) in page.rows.iter().enumerate() {
        let (g, k) = (i / 16, i % 16);
        let end = PAGE - 36 * g;
        u16le(&mut b, end - 4 - 2 * (k + 1), (at - PAGE_HEADER) as u16);
        b[at..at + row.len()].copy_from_slice(row);
        at += row.len();
    }
    for g in 0..n.div_ceil(16) {
        let in_group = (n - g * 16).min(16);
        let flags = if in_group == 16 { 0xffff } else { (1u16 << in_group) - 1 };
        let end = PAGE - 36 * g;
        u16le(&mut b, end - 4, flags); // present
        u16le(&mut b, end - 2, flags); // written in the last transaction
    }
    b
}

fn index_page(index: u32, kind: u32, next: u32, first_data: Option<u32>) -> Vec<u8> {
    let mut b = vec![0u8; PAGE];
    u32le(&mut b, 0x04, index);
    u32le(&mut b, 0x08, kind);
    u32le(&mut b, 0x0c, next);
    u32le(&mut b, 0x10, 1);
    b[0x1b] = 0x64;
    u16le(&mut b, 0x20, 0x1fff);
    u16le(&mut b, 0x22, 0x1fff);
    u16le(&mut b, 0x24, 0x03ec);
    u32le(&mut b, 0x28, index);
    u32le(&mut b, 0x2c, first_data.unwrap_or(0x03ff_ffff));
    u32le(&mut b, 0x30, 0x03ff_ffff);
    u16le(&mut b, 0x3a, 0x1fff);
    for e in 0..0x3ec {
        u32le(&mut b, 0x3c + 4 * e, 0x1fff_fff8);
    }
    b
}

/// Lays out tables (in the order given, one per type) into a complete DeviceSQL file.
fn database(tables: Vec<(u32, Vec<RowFn>)>) -> Vec<u8> {
    let laid: Vec<(u32, Vec<DataPage>)> = tables.into_iter().map(|(k, rows)| (k, paginate(rows))).collect();
    // Page numbers: the header, then per table its index page and either its data pages or, when
    // empty, a blank page (rekordbox's "empty candidate"). Non-empty tables point past the end.
    let mut next_page = 1u32;
    let mut plan = Vec::new();
    for (kind, pages) in &laid {
        let index = next_page;
        let first = index + 1;
        next_page += 1 + pages.len().max(1) as u32;
        plan.push((*kind, index, first, pages.len() as u32));
    }
    let mut past_end = next_page;
    let mut file = vec![0u8; PAGE * next_page as usize];
    let mut header_tables = Vec::new();
    let mut seq = 2u32;
    for ((kind, index, first, count), (_, pages)) in plan.iter().zip(&laid) {
        let (empty_candidate, last) = if *count == 0 {
            (*first, *index)
        } else {
            past_end += 1;
            (past_end - 1, first + count - 1)
        };
        let ip = index_page(*index, *kind, *first, (*count > 0).then_some(*first));
        file[*index as usize * PAGE..][..PAGE].copy_from_slice(&ip);
        for (n, page) in pages.iter().enumerate() {
            let at = first + n as u32;
            let next = if n + 1 == pages.len() { empty_candidate } else { at + 1 };
            let dp = data_page(at, *kind, next, seq, page);
            seq += 1;
            file[at as usize * PAGE..][..PAGE].copy_from_slice(&dp);
        }
        header_tables.push([*kind, empty_candidate, *index, last]);
    }
    // rekordbox does not store a trailing blank page (the last table's, when it is empty).
    if plan.last().is_some_and(|p| p.3 == 0) {
        file.truncate(file.len() - PAGE);
    }
    u32le(&mut file, 0x04, PAGE as u32);
    u32le(&mut file, 0x08, header_tables.len() as u32);
    u32le(&mut file, 0x0c, past_end);
    u32le(&mut file, 0x10, 5);
    u32le(&mut file, 0x14, seq);
    for (i, t) in header_tables.iter().enumerate() {
        for (j, v) in t.iter().enumerate() {
            u32le(&mut file, 0x1c + 16 * i + 4 * j, *v);
        }
    }
    file
}

/// `export.pdb` for a library.
pub fn export_pdb(lib: &Library) -> Vec<u8> {
    let mut entries = Vec::new();
    for (playlist, tracks) in &lib.entries {
        for (i, t) in tracks.iter().enumerate() {
            entries.push(entry_row(i as u32 + 1, *t, *playlist));
        }
    }
    let tables: Vec<(u32, Vec<RowFn>)> = vec![
        (0, lib.tracks.iter().map(track_row).collect()),
        (1, lib.genres.iter().map(|(id, n)| id_name_row(*id, n)).collect()),
        (2, lib.artists.iter().map(|(id, n)| artist_row(*id, n)).collect()),
        (3, lib.albums.iter().map(album_row).collect()),
        (4, lib.labels.iter().map(|(id, n)| id_name_row(*id, n)).collect()),
        (5, lib.keys.iter().map(|(id, n)| key_row(*id, n)).collect()),
        (6, hex_rows(defaults::COLORS)),
        (7, lib.playlists.iter().map(playlist_row).collect()),
        (8, entries),
        (9, vec![]),
        (10, vec![]),
        (11, vec![]),
        (12, vec![]),
        (13, vec![]),
        (14, vec![]),
        (15, vec![]),
        (16, hex_rows(defaults::COLUMNS)),
        (17, hex_rows(defaults::MENU_17)),
        (18, hex_rows(defaults::MENU_18)),
        (19, hex_rows(defaults::MENU_19)),
    ];
    database(tables)
}

/// `exportExt.pdb` with rekordbox's default "My Tag" categories and no tags on tracks.
pub fn export_ext_pdb() -> Vec<u8> {
    let tables: Vec<(u32, Vec<RowFn>)> = (0..9)
        .map(|k| {
            (
                k,
                match k {
                    3 => hex_rows(defaults::EXT_TAGS),
                    7 => hex_rows(defaults::EXT_7),
                    _ => vec![],
                },
            )
        })
        .collect();
    database(tables)
}

#[cfg(test)]
mod tests {
    use super::*;
    use binrw::BinRead;
    use rekordcrate::pdb::{Header, PageType, Row};

    fn template(name: &str) -> Option<Vec<u8>> {
        let home = std::env::var("CARGO_HOME").map(std::path::PathBuf::from).or_else(|_| {
            std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).map(|h| std::path::Path::new(&h).join(".cargo"))
        });
        let reg = home.ok()?.join("registry").join("src");
        for idx in std::fs::read_dir(reg).ok()?.flatten() {
            let p = idx.path().join("rekordcrate-0.3.0/data/complete_export/empty/PIONEER/rekordbox").join(name);
            if let Ok(b) = std::fs::read(p) {
                return Some(b);
            }
        }
        None
    }

    /// Fields that only record rekordbox's own editing history: page sequence numbers, where
    /// a table's spare page points, and the file's next free page.
    fn mask_history(f: &[u8]) -> Vec<u8> {
        let mut f = f.to_vec();
        let tables = u32::from_le_bytes([f[8], f[9], f[10], f[11]]) as usize;
        f[0x0c..0x10].fill(0);
        f[0x14..0x18].fill(0);
        for t in 0..tables {
            f[0x1c + 16 * t + 4..0x1c + 16 * t + 8].fill(0);
        }
        for p in 1..f.len() / PAGE {
            let o = p * PAGE;
            f[o + 0x10..o + 0x14].fill(0);
            if f[o + 0x1b] & 0x40 == 0 && f[o + 0x08..o + 0x0c] != [0, 0, 0, 0] {
                f[o + 0x0c..o + 0x10].fill(0); // last data page points to the spare page
            }
        }
        f
    }

    #[test]
    fn strings_use_the_devicesql_encodings() {
        assert_eq!(string(""), [0x03]);
        assert_eq!(string("ON"), [0x07, b'O', b'N']);
        assert_eq!(string("é"), [0x90, 0x06, 0x00, 0x00, 0xe9, 0x00]);
        let long = "a".repeat(130);
        assert_eq!(&string(&long)[..4], &[0x40, 134, 0, 0]);
    }

    /// With no music, our files must equal rekordbox's empty export except for its history fields.
    #[test]
    fn an_empty_library_matches_rekordbox_s_empty_export() {
        let (Some(pdb), Some(ext)) = (template("export.pdb"), template("exportExt.pdb")) else {
            eprintln!("rekordcrate test data not found; skipped");
            return;
        };
        let ours = export_pdb(&Library::default());
        assert_eq!(ours.len(), pdb.len());
        let (a, b) = (mask_history(&ours), mask_history(&pdb));
        for p in 0..a.len() / PAGE {
            assert_eq!(a[p * PAGE..][..PAGE], b[p * PAGE..][..PAGE], "export.pdb page {p} differs");
        }
        let ours = export_ext_pdb();
        assert_eq!(mask_history(&ours), mask_history(&ext), "exportExt.pdb differs");
    }

    fn sample() -> Library {
        let tracks = (1..=40)
            .map(|i| Track {
                id: i,
                title: format!("Canción {i}"),
                artist_id: 1 + i % 2,
                album_id: 1,
                genre_id: 1,
                key_id: 1,
                file_path: format!("/Music/House/track {i}.mp3"),
                file_size: 5_000_000 + i,
                file_type: 1,
                sample_rate: 44_100,
                sample_depth: 16,
                bitrate: 320,
                duration_s: 300,
                tempo: 12_400,
                analyze_path: format!("/PIONEER/USBANLZ/P001/{i:08X}/ANLZ0000.DAT"),
                analyze_date: "2026-12-12".into(),
                date_added: "2026-12-12".into(),
                ..Default::default()
            })
            .collect();
        Library {
            tracks,
            artists: vec![(1, "Artist One".into()), (2, "Ärtist Two".into())],
            albums: vec![Album { id: 1, name: "An Album".into(), artist_id: 1 }],
            genres: vec![(1, "House".into())],
            labels: vec![],
            keys: vec![(1, "8A".into())],
            playlists: vec![
                PlaylistNode { id: 1, parent_id: 0, name: "Crates".into(), is_folder: true, sort_order: 0 },
                PlaylistNode { id: 2, parent_id: 1, name: "Warm up".into(), is_folder: false, sort_order: 0 },
            ],
            entries: vec![(2, vec![3, 1, 2])],
        }
    }

    /// rekordcrate (an independent reader) walks every table and finds what we wrote.
    #[test]
    fn rekordcrate_reads_tracks_across_pages_and_playlists() {
        let bytes = export_pdb(&sample());
        let mut r = std::io::Cursor::new(&bytes);
        let header = Header::read(&mut r).expect("header");
        let mut found: std::collections::HashMap<String, Vec<String>> = Default::default();
        let mut track_pages = 0;
        for t in &header.tables {
            let pages = header.read_pages(&mut r, binrw::Endian::Little, (&t.first_page, &t.last_page)).expect("pages");
            for p in pages.into_iter().filter(|p| p.has_data()) {
                if t.page_type == PageType::Tracks {
                    track_pages += 1;
                }
                for g in &p.row_groups {
                    for row in g.present_rows() {
                        let kind = match &row {
                            Row::Track(_) => "track",
                            Row::Artist(_) => "artist",
                            Row::Album(_) => "album",
                            Row::Key(_) => "key",
                            Row::PlaylistTreeNode(_) => "playlist",
                            Row::PlaylistEntry(_) => "entry",
                            Row::Genre(_) => "genre",
                            Row::ColumnEntry(_) => "column",
                            Row::Color(_) => "color",
                            _ => "other",
                        };
                        found.entry(kind.into()).or_default().push(format!("{row:?}"));
                    }
                }
            }
        }
        let count = |k: &str| found.get(k).map_or(0, Vec::len);
        assert_eq!(count("track"), 40);
        assert!(track_pages > 1, "40 tracks need several pages");
        assert_eq!((count("artist"), count("album"), count("key"), count("genre")), (2, 1, 1, 1));
        assert_eq!((count("playlist"), count("entry"), count("color"), count("column")), (2, 3, 8, 27));
        let t = found["track"].iter().find(|t| t.contains("Canción 7")).expect("track 7");
        assert!(t.contains("/Music/House/track 7.mp3") && t.contains("track 7.mp3"));
        assert!(t.contains("tempo: 12400") && t.contains("ANLZ0000.DAT"));
        assert!(found["artist"].iter().any(|a| a.contains("Ärtist Two")));
        assert!(found["playlist"].iter().any(|p| p.contains("Warm up")));
    }

    #[test]
    fn pages_never_overflow() {
        let mut lib = sample();
        for t in &mut lib.tracks {
            t.title = "x".repeat(300);
            t.comment = "y".repeat(300);
        }
        let bytes = export_pdb(&lib);
        for p in 1..bytes.len() / PAGE {
            let o = p * PAGE;
            if bytes[o + 0x1b] == 0x24 {
                let free = u16::from_le_bytes([bytes[o + 0x1c], bytes[o + 0x1d]]) as usize;
                let used = u16::from_le_bytes([bytes[o + 0x1e], bytes[o + 0x1f]]) as usize;
                assert!(free + used <= PAGE_ROOM);
            }
        }
    }
}
