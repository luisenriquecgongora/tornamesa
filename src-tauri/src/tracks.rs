//! The read-only track scan: every audio file under a folder, what Serato and rekordbox already
//! know about it, whether the player can play it, and where its beat grid and cues will come
//! from in the chosen mode. Nothing is written anywhere.

use crate::audio;
use crate::rekordbox_xml::{self, RbLibrary};
use crate::serato::{self, path_key};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Serato first, then rekordbox, then our own analysis.
    Mixed,
    /// Serato data as it is; our own analysis only where Serato has none.
    Serato,
    /// Ignore DJ software data: analyse everything, one playlist per folder.
    Auto,
}

impl std::str::FromStr for Mode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s.to_ascii_lowercase().as_str() {
            "mixed" => Ok(Mode::Mixed),
            "serato" => Ok(Mode::Serato),
            "auto" | "automatic" => Ok(Mode::Auto),
            other => Err(format!("unknown mode '{other}' (use mixed, serato or auto)")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Serato,
    Rekordbox,
    /// Tornamesa analyses the audio itself (phase 5).
    Analysis,
}

/// What each source has for one track.
#[derive(Debug, Clone, Copy, Default)]
pub struct Known {
    pub serato_grid: bool,
    pub serato_cues: bool,
    pub rekordbox_grid: bool,
    pub rekordbox_cues: bool,
}

/// Where the beat grid and the cues come from, by mode. Cues are `None` when no source has any:
/// analysis makes a grid, not cue points.
pub fn choose(mode: Mode, k: Known) -> (Source, Option<Source>) {
    match mode {
        Mode::Auto => (Source::Analysis, None),
        Mode::Serato => (
            if k.serato_grid { Source::Serato } else { Source::Analysis },
            k.serato_cues.then_some(Source::Serato),
        ),
        Mode::Mixed => (
            if k.serato_grid {
                Source::Serato
            } else if k.rekordbox_grid {
                Source::Rekordbox
            } else {
                Source::Analysis
            },
            if k.serato_cues {
                Some(Source::Serato)
            } else if k.rekordbox_cues {
                Some(Source::Rekordbox)
            } else {
                None
            },
        ),
    }
}

/// Which playlist kinds a mode puts on the drive.
pub fn playlist_kinds(mode: Mode) -> &'static [PlaylistKind] {
    match mode {
        Mode::Mixed => &[PlaylistKind::Crate, PlaylistKind::Rekordbox, PlaylistKind::Folder],
        Mode::Serato => &[PlaylistKind::Crate],
        Mode::Auto => &[PlaylistKind::Folder],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlaylistKind {
    Crate,
    Rekordbox,
    Folder,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    pub name: String,
    pub kind: PlaylistKind,
    pub tracks: usize,
    /// Entries pointing at files that are not on the drive (moved or deleted).
    pub missing: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub path: String,
    pub note: String,
    pub playable: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub serato: usize,
    pub rekordbox: usize,
    pub analysis: usize,
    pub none: usize,
}

impl Counts {
    fn add(&mut self, s: Option<Source>) {
        match s {
            Some(Source::Serato) => self.serato += 1,
            Some(Source::Rekordbox) => self.rekordbox += 1,
            Some(Source::Analysis) => self.analysis += 1,
            None => self.none += 1,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub folder: String,
    pub drive_root: String,
    pub mode: Mode,
    pub tracks: usize,
    pub bytes: u64,
    pub by_ext: Vec<(String, usize)>,
    pub unplayable: usize,
    pub cautions: usize,
    /// Why files cannot play, most common first: ("32-bit float samples", 812).
    pub unplayable_reasons: Vec<(String, usize)>,
    pub grid_from: Counts,
    pub cues_from: Counts,
    pub cue_points: usize,
    pub with_key: usize,
    pub serato_library: usize,
    pub rekordbox_tracks: usize,
    pub rekordbox_matched: usize,
    pub playlists: Vec<Playlist>,
    /// Unplayable files and cautions, at most 300.
    pub problems: Vec<Problem>,
    pub seconds: f64,
}

pub struct Options {
    pub folder: PathBuf,
    pub mode: Mode,
    pub rekordbox_xml: Option<PathBuf>,
}

const SKIP_DIRS: [&str; 5] = ["PIONEER", "_Serato_", "System Volume Information", "Tornamesa", ".tornamesa"];

fn skipped(name: &str) -> bool {
    name.starts_with('.') || name.starts_with('$') || SKIP_DIRS.iter().any(|d| d.eq_ignore_ascii_case(name))
}

/// The drive a folder lives on: the nearest parent with a `_Serato_` folder, otherwise the
/// volume root (`F:\`, or `/Volumes/<name>` on a Mac).
pub fn drive_root(folder: &Path) -> PathBuf {
    if let Some(p) = folder.ancestors().find(|p| p.join("_Serato_").is_dir()) {
        return p.to_path_buf();
    }
    let parts: Vec<_> = folder.components().collect();
    if parts.len() >= 3 && parts[1].as_os_str() == "Volumes" {
        return parts[..3].iter().collect();
    }
    folder.ancestors().last().unwrap_or(folder).to_path_buf()
}

/// Folder playlist name for a file, relative to the scanned folder.
pub fn folder_playlist(folder: &Path, file: &Path) -> String {
    let parent = file.parent().unwrap_or(folder);
    match parent.strip_prefix(folder) {
        Ok(rel) if !rel.as_os_str().is_empty() => {
            rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join(" / ")
        }
        _ => folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Music".into()),
    }
}

/// Every audio file under a folder, skipping system folders and Tornamesa's own output, sorted.
pub fn list_files(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = walkdir::WalkDir::new(folder)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !(e.file_type().is_dir() && skipped(&e.file_name().to_string_lossy())))
        .flatten()
        .filter(|e| e.file_type().is_file() && audio::is_audio(e.path()))
        .map(|e| e.into_path())
        .collect();
    files.sort();
    files
}

struct FileResult {
    key: String,
    rel: String,
    ext: String,
    size: u64,
    play: audio::Playability,
    grid: Source,
    cues: Option<Source>,
    cue_points: usize,
    has_key: bool,
    rb_index: Option<usize>,
    playlist: String,
}

pub fn scan(opts: &Options, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<Report, String> {
    let started = Instant::now();
    let folder = &opts.folder;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    let root = drive_root(folder);
    let files = list_files(folder);
    let total = files.len();
    progress(0, total);

    let use_serato = opts.mode != Mode::Auto;
    let use_rekordbox = opts.mode == Mode::Mixed;
    let library = if use_serato { serato::read_library(&root) } else { serato::Library::default() };
    let rb: RbLibrary = match (&opts.rekordbox_xml, use_rekordbox) {
        (Some(p), true) => {
            let xml = std::fs::read_to_string(p).map_err(|e| format!("could not read {}: {e}", p.display()))?;
            rekordbox_xml::parse(&xml)
        }
        _ => RbLibrary::default(),
    };
    let rb_index = rb.by_name_and_size();

    let done = AtomicUsize::new(0);
    let results: Vec<FileResult> = files
        .par_iter()
        .map(|path| {
            let rel_to_root = path.strip_prefix(&root).unwrap_or(path).to_string_lossy().to_string();
            let key = path_key(&rel_to_root);
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            let play = audio::check(path);
            let tags = if use_serato { serato::read_file_tags(path) } else { serato::FileTags::default() };
            let db = library.tracks.get(&key);
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let rb_i = if use_rekordbox { rb_index.get(&(name, size)).copied() } else { None };
            let rbt = rb_i.map(|i| &rb.tracks[i]);
            let known = Known {
                serato_grid: !tags.grid.is_empty(),
                serato_cues: !tags.markers.cues.is_empty(),
                rekordbox_grid: rbt.is_some_and(|t| !t.tempos.is_empty()),
                rekordbox_cues: rbt.is_some_and(|t| !t.marks.is_empty()),
            };
            let (grid, cues) = choose(opts.mode, known);
            let cue_points = match cues {
                Some(Source::Serato) => tags.markers.cues.len(),
                Some(Source::Rekordbox) => rbt.map_or(0, |t| t.marks.iter().filter(|m| m.kind == 0).count()),
                _ => 0,
            };
            let has_key = opts.mode != Mode::Auto
                && (tags.key.is_some() || db.is_some_and(|d| d.key.is_some()) || rbt.is_some_and(|t| t.key.is_some()));
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n % 200 == 0 || n == total {
                progress(n, total);
            }
            FileResult {
                key,
                rel: path.strip_prefix(folder).unwrap_or(path).to_string_lossy().to_string(),
                ext,
                size,
                play,
                grid,
                cues,
                cue_points,
                has_key,
                rb_index: rb_i,
                playlist: folder_playlist(folder, path),
            }
        })
        .collect();

    let mut by_ext: BTreeMap<String, usize> = BTreeMap::new();
    let (mut grid_from, mut cues_from) = (Counts::default(), Counts::default());
    let mut problems = Vec::new();
    let (mut unplayable, mut cautions) = (0, 0);
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    let found: HashSet<&str> = results.iter().map(|r| r.key.as_str()).collect();
    let mut folders: BTreeMap<&str, usize> = BTreeMap::new();
    let mut rb_found: HashSet<usize> = HashSet::new();
    for r in &results {
        *by_ext.entry(r.ext.clone()).or_default() += 1;
        grid_from.add(Some(r.grid));
        cues_from.add(r.cues);
        *folders.entry(r.playlist.as_str()).or_default() += 1;
        if let Some(i) = r.rb_index {
            rb_found.insert(i);
        }
        if let Some(note) = &r.play.note {
            if r.play.playable {
                cautions += 1;
            } else {
                unplayable += 1;
                *reasons.entry(reason_group(note)).or_default() += 1;
            }
            if problems.len() < 300 {
                problems.push(Problem { path: r.rel.clone(), note: note.clone(), playable: r.play.playable });
            }
        }
    }
    problems.sort_by_key(|p| p.playable);

    let kinds = playlist_kinds(opts.mode);
    let mut playlists = Vec::new();
    if kinds.contains(&PlaylistKind::Crate) {
        for c in &library.crates {
            let hits = c.tracks.iter().filter(|t| found.contains(path_key(t).as_str())).count();
            playlists.push(Playlist { name: c.name.clone(), kind: PlaylistKind::Crate, tracks: hits, missing: c.tracks.len() - hits });
        }
    }
    if kinds.contains(&PlaylistKind::Rekordbox) {
        let ids: HashMap<&str, usize> = rb.tracks.iter().enumerate().map(|(i, t)| (t.id.as_str(), i)).collect();
        for p in &rb.playlists {
            let hits = p.tracks.iter().filter(|id| ids.get(id.as_str()).is_some_and(|i| rb_found.contains(i))).count();
            playlists.push(Playlist { name: p.name.clone(), kind: PlaylistKind::Rekordbox, tracks: hits, missing: p.tracks.len() - hits });
        }
    }
    if kinds.contains(&PlaylistKind::Folder) {
        for (name, n) in &folders {
            playlists.push(Playlist { name: name.to_string(), kind: PlaylistKind::Folder, tracks: *n, missing: 0 });
        }
    }

    let mut unplayable_reasons: Vec<(String, usize)> = reasons.into_iter().collect();
    unplayable_reasons.sort_by(|a, b| b.1.cmp(&a.1));
    let mut by_ext: Vec<(String, usize)> = by_ext.into_iter().collect();
    by_ext.sort_by(|a, b| b.1.cmp(&a.1));
    Ok(Report {
        folder: folder.display().to_string(),
        drive_root: root.display().to_string(),
        mode: opts.mode,
        tracks: results.len(),
        bytes: results.iter().map(|r| r.size).sum(),
        by_ext,
        unplayable,
        cautions,
        unplayable_reasons,
        grid_from,
        cues_from,
        cue_points: results.iter().map(|r| r.cue_points).sum(),
        with_key: results.iter().filter(|r| r.has_key).count(),
        serato_library: library.tracks.len(),
        rekordbox_tracks: rb.tracks.len(),
        rekordbox_matched: rb_found.len(),
        playlists,
        problems,
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// The part of a note before its explanation: "32-bit float samples; players need ..." groups as
/// "32-bit float samples".
pub fn reason_group(note: &str) -> String {
    note.split(';').next().unwrap_or(note).trim().to_string()
}

/// A short plain-text summary for the CLI.
pub fn summary(r: &Report) -> String {
    let gb = r.bytes as f64 / 1e9;
    let mut s = format!(
        "Scanned {} ({:.1} GB) in {:.1} s, mode {:?}\nDrive root: {}\n",
        r.tracks, gb, r.seconds, r.mode, r.drive_root
    );
    s += &format!(
        "Formats: {}\n",
        r.by_ext.iter().map(|(e, n)| format!("{n} {e}")).collect::<Vec<_>>().join(", ")
    );
    s += &format!("Not playable on the XDJ-XZ: {}   Cautions: {}\n", r.unplayable, r.cautions);
    for (why, n) in &r.unplayable_reasons {
        s += &format!("  {n:>5}  {why}\n");
    }
    s += &format!(
        "Beat grid from: Serato {}, rekordbox {}, own analysis {}\n",
        r.grid_from.serato, r.grid_from.rekordbox, r.grid_from.analysis
    );
    s += &format!(
        "Cues from: Serato {}, rekordbox {}, none {} ({} cue points)\n",
        r.cues_from.serato, r.cues_from.rekordbox, r.cues_from.none, r.cue_points
    );
    s += &format!(
        "Serato library: {} tracks   rekordbox XML: {} tracks, {} found on the drive\n",
        r.serato_library, r.rekordbox_tracks, r.rekordbox_matched
    );
    let count = |k: PlaylistKind| r.playlists.iter().filter(|p| p.kind == k).count();
    s += &format!(
        "Playlists: {} Serato crates, {} rekordbox, {} folders\n",
        count(PlaylistKind::Crate),
        count(PlaylistKind::Rekordbox),
        count(PlaylistKind::Folder)
    );
    for p in r.problems.iter().filter(|p| !p.playable).take(10) {
        s += &format!("  cannot play: {}  ({})\n", p.path, p.note);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(sg: bool, sc: bool, rg: bool, rc: bool) -> Known {
        Known { serato_grid: sg, serato_cues: sc, rekordbox_grid: rg, rekordbox_cues: rc }
    }

    #[test]
    fn mixed_prefers_serato_then_rekordbox_then_analysis() {
        assert_eq!(choose(Mode::Mixed, known(true, true, true, true)), (Source::Serato, Some(Source::Serato)));
        assert_eq!(choose(Mode::Mixed, known(false, false, true, true)), (Source::Rekordbox, Some(Source::Rekordbox)));
        assert_eq!(choose(Mode::Mixed, known(true, false, false, true)), (Source::Serato, Some(Source::Rekordbox)));
        assert_eq!(choose(Mode::Mixed, known(false, false, false, false)), (Source::Analysis, None));
    }

    #[test]
    fn serato_mode_ignores_rekordbox_and_auto_ignores_everything() {
        assert_eq!(choose(Mode::Serato, known(false, false, true, true)), (Source::Analysis, None));
        assert_eq!(choose(Mode::Auto, known(true, true, true, true)), (Source::Analysis, None));
    }

    #[test]
    fn each_mode_has_its_playlists() {
        assert_eq!(playlist_kinds(Mode::Auto), &[PlaylistKind::Folder]);
        assert_eq!(playlist_kinds(Mode::Serato), &[PlaylistKind::Crate]);
        assert_eq!(playlist_kinds(Mode::Mixed).len(), 3);
        assert_eq!("automatic".parse::<Mode>(), Ok(Mode::Auto));
        assert!("loud".parse::<Mode>().is_err());
    }

    #[test]
    fn reasons_group_by_their_first_part() {
        assert_eq!(reason_group("32-bit float samples; players need 16 or 24-bit PCM"), "32-bit float samples");
        assert_eq!(reason_group("could not read the audio header"), "could not read the audio header");
    }

    #[test]
    fn folder_playlists_are_named_by_their_path() {
        let root = Path::new("F:/Music");
        assert_eq!(folder_playlist(root, Path::new("F:/Music/House/Deep/a.mp3")), "House / Deep");
        assert_eq!(folder_playlist(root, Path::new("F:/Music/a.mp3")), "Music");
    }

    #[test]
    fn a_folder_scan_reads_serato_crates_tags_and_flags_unplayable_files() {
        // A throwaway drive: _Serato_ with a crate, a WAV the player can't play, an MP3 with
        // Serato grid and cues, and a rekordbox XML for a moved file.
        let drive = std::env::temp_dir().join(format!("tornamesa-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        let music = drive.join("Music").join("House");
        std::fs::create_dir_all(&music).unwrap();
        std::fs::create_dir_all(drive.join("_Serato_").join("Subcrates")).unwrap();
        std::fs::write(drive.join("_Serato_").join("database V2"), serato::tests::database_with("Music/House/a.mp3", "124", "8A")).unwrap();
        let mut c = b"otrk".to_vec();
        let p: Vec<u8> = "Music/House/a.mp3".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        let mut ptrk = b"ptrk".to_vec();
        ptrk.extend((p.len() as u32).to_be_bytes());
        ptrk.extend(&p);
        c.extend((ptrk.len() as u32).to_be_bytes());
        c.extend(ptrk);
        std::fs::write(drive.join("_Serato_").join("Subcrates").join("Peak.crate"), c).unwrap();

        use id3::TagLike;
        let mut tag = id3::Tag::new();
        tag.add_frame(id3::frame::EncapsulatedObject {
            mime_type: "application/octet-stream".into(),
            filename: String::new(),
            description: "Serato Markers2".into(),
            data: serato::tests::markers2_geob(),
        });
        tag.add_frame(id3::frame::EncapsulatedObject {
            mime_type: "application/octet-stream".into(),
            filename: String::new(),
            description: "Serato BeatGrid".into(),
            data: serato::tests::beatgrid_geob(124.0),
        });
        let mp3 = music.join("a.mp3");
        std::fs::write(&mp3, [0xFFu8, 0xFB, 0x90, 0x00]).unwrap();
        tag.write_to_path(&mp3, id3::Version::Id3v24).unwrap();

        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend(16u32.to_le_bytes());
        wav.extend(3u16.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(44_100u32.to_le_bytes());
        wav.extend(352_800u32.to_le_bytes());
        wav.extend(8u16.to_le_bytes());
        wav.extend(32u16.to_le_bytes());
        std::fs::write(music.join("b.wav"), &wav).unwrap();
        std::fs::write(music.join("notes.txt"), "not music").unwrap();

        let xml = rekordbox_xml::tests::XML.replace(r#"Size="99""#, &format!(r#"Size="{}""#, wav.len())).replace("plain.wav", "b.wav");
        let xml_path = drive.join("rb.xml");
        std::fs::write(&xml_path, xml).unwrap();

        let opts = Options { folder: drive.join("Music"), mode: Mode::Mixed, rekordbox_xml: Some(xml_path) };
        let r = scan(&opts, &|_, _| {}).unwrap();
        assert_eq!(r.tracks, 2);
        assert_eq!(r.drive_root, drive.display().to_string());
        assert_eq!(r.unplayable, 1);
        assert!(r.problems[0].note.contains("float"));
        assert_eq!(r.unplayable_reasons, vec![("32-bit float samples".to_string(), 1)]);
        assert_eq!(r.grid_from.serato, 1);
        assert_eq!(r.grid_from.analysis, 1);
        assert_eq!(r.cues_from.serato, 1);
        assert_eq!(r.cue_points, 1);
        assert_eq!(r.serato_library, 1);
        assert_eq!(r.rekordbox_matched, 1);
        let peak = r.playlists.iter().find(|p| p.name == "Peak").unwrap();
        assert_eq!((peak.tracks, peak.missing), (1, 0));
        let friday = r.playlists.iter().find(|p| p.name == "Gigs / Friday").unwrap();
        assert_eq!((friday.tracks, friday.missing), (1, 1));
        assert!(r.playlists.iter().any(|p| p.kind == PlaylistKind::Folder && p.name == "House" && p.tracks == 2));

        let auto = scan(&Options { mode: Mode::Auto, ..opts }, &|_, _| {}).unwrap();
        assert_eq!(auto.grid_from.analysis, 2);
        assert!(auto.playlists.iter().all(|p| p.kind == PlaylistKind::Folder));
        std::fs::remove_dir_all(&drive).unwrap();
    }
}
