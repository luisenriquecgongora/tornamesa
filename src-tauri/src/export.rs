//! "Prepare": writes the drive's `PIONEER` folder so players can use it with no laptop: one
//! analysis folder per track (beat grid, cues, waveforms) and the track database with playlists.
//! Music files are only read. Tracks that did not change since the last run are left as they are
//! (`prepared.rs`). Nothing outside `PIONEER/` (and `.tornamesa/`, for what is remembered) is written, nothing is deleted, and an existing rekordbox export is only replaced when the caller says so.

use crate::anlz;
use crate::audio;
use crate::beats;
use crate::key;
use crate::pdb;
use crate::prepared::{New, Prepared};
use crate::rekordbox_xml::{self, RbLibrary};
use crate::serato::{self, path_key};
use crate::tracks::{self, choose, drive_root, folder_playlist, list_files, Known, Mode, Source};
use crate::waveform;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Default)]
pub struct Options {
    pub scan: tracks::Options,
    /// false: do everything except writing (a preview).
    pub write: bool,
    /// Allow replacing an export that already exists in `PIONEER/rekordbox`.
    pub replace: bool,
    /// Only the first N tracks (in path order), for trying things out.
    pub limit: Option<usize>,
    /// Listen to tracks that have no grid and find their beats (slow; only when writing).
    pub beats: bool,
    /// Set to true from elsewhere to stop the run. The track database is written last, so a stopped
    /// run leaves the drive's old one in place.
    pub stop: Arc<AtomicBool>,
}

/// What a run would meet on the drive, to show before asking for a yes.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub pioneer_dir: String,
    /// The drive already has an export, which a run would replace.
    pub existing: bool,
    /// Why nothing can be written there.
    pub refused: Option<String>,
}

pub fn check(folder: &Path) -> Result<Check, String> {
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    let pioneer = drive_root(&std::path::absolute(folder).map_err(|e| e.to_string())?).join("PIONEER");
    Ok(Check { existing: has_export(&pioneer), pioneer_dir: pioneer.display().to_string(), refused: refusal(folder).err() })
}

fn has_export(pioneer: &Path) -> bool {
    pioneer.join("rekordbox").join("export.pdb").exists()
}

/// Refuses the computer's own drive.
fn refusal(folder: &Path) -> Result<(), String> {
    let volume = volume_root(folder).map_err(|e| format!("could not find the drive of {}: {e}", folder.display()))?;
    if is_system_root(&volume) {
        return Err(format!(
            "{} is on the computer's own drive, which players cannot read; put the music on a USB stick or external drive first",
            folder.display()
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub path: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub drive_root: String,
    pub pioneer_dir: String,
    pub wrote: bool,
    pub replaced_export: bool,
    pub tracks: usize,
    /// Of `tracks`, the ones already on the drive exactly like this.
    pub unchanged: usize,
    pub skipped_unplayable: usize,
    pub with_grid: usize,
    /// Tracks written with no beat grid: playable, but without sync.
    pub without_grid: usize,
    /// Of `with_grid`, the ones whose beats Tornamesa found itself.
    pub beats_found: usize,
    /// Tracks listened to that have no steady beat.
    pub beats_unclear: usize,
    /// Tracks with no key in their tags whose key Tornamesa found itself.
    pub keys_found: usize,
    pub with_cues: usize,
    pub cue_points: usize,
    pub playlists: usize,
    pub files_written: usize,
    pub bytes_written: u64,
    /// Files that could not be decoded or written, at most 300.
    pub failures: Vec<Failure>,
    pub seconds: f64,
}

/// What we learn about one track.
struct Out {
    player_path: String,
    key: String,
    name_size: (String, u64),
    size: u64,
    ext: String,
    title: String,
    artist: String,
    album: String,
    /// Who the album is by: its album artist, or the track's artist when the tag has none.
    album_artist: String,
    genre: String,
    musical_key: String,
    year: u16,
    comment: String,
    bpm: f64,
    duration_ms: u32,
    sample_rate: u32,
    bits: Option<u32>,
    has_grid: bool,
    /// Tornamesa listened to it: whether it found a steady beat.
    listened: Option<bool>,
    key_found: bool,
    cue_points: usize,
    analyze_path: String,
    playlist: String,
    unchanged: bool,
    added: String,
    analyzed: String,
}

/// Title, artist and so on from ID3 (MP3, WAV, AIFF); other files fall back to Serato or the name.
#[derive(Default)]
struct Meta {
    title: String,
    artist: String,
    album: String,
    album_artist: String,
    genre: String,
    year: u16,
    comment: String,
}

fn read_meta(path: &Path) -> Meta {
    use id3::TagLike;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    if !matches!(ext.as_str(), "mp3" | "wav" | "aif" | "aiff") {
        return Meta::default();
    }
    let Ok(tag) = id3::Tag::read_from_path(path) else { return Meta::default() };
    let s = |v: Option<&str>| v.unwrap_or_default().trim().to_string();
    let genre = tag.genre_parsed().map(|g| g.trim().to_string()).unwrap_or_default();
    let comment = tag.comments().next().map(|c| c.text.trim().to_string()).unwrap_or_default();
    Meta {
        title: s(tag.title()),
        artist: s(tag.artist()),
        album: s(tag.album()),
        album_artist: s(tag.album_artist()),
        genre,
        year: tag.year().filter(|y| (1..=9999).contains(y)).unwrap_or(0) as u16,
        comment,
    }
}

/// Today as `YYYY-MM-DD` (UTC), without a date library.
pub fn today() -> String {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400) as i64;
    civil_date(days)
}

/// Days since 1970-01-01 to a calendar date (Howard Hinnant's algorithm).
pub fn civil_date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The root of the drive the computer runs from (`C:\\` on Windows, `/` on a Mac). Players never
/// read it, and music must not be copied there.
pub fn is_system_root(root: &Path) -> bool {
    if root == Path::new("/") {
        return true;
    }
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let r = root.to_string_lossy().trim_end_matches(['\\', '/']).to_ascii_uppercase();
    r == system.trim_end_matches(['\\', '/']).to_ascii_uppercase()
}

/// The disk a folder is really on, following links: `C:\\`, `F:\\`, or `/Volumes/<name>` on a Mac.
/// Unlike [`drive_root`], a `_Serato_` folder does not count: Serato also keeps one in the
/// computer's own Music folder.
fn volume_root(folder: &Path) -> std::io::Result<PathBuf> {
    let real = std::fs::canonicalize(folder)?;
    // Windows returns the verbatim form, `\\?\C:\Music`.
    let text = real.to_string_lossy();
    let real = text.strip_prefix(r"\\?\").map(PathBuf::from).unwrap_or_else(|| real.clone());
    let parts: Vec<_> = real.components().collect();
    if parts.len() >= 3 && parts[1].as_os_str() == "Volumes" {
        return Ok(parts[..3].iter().collect());
    }
    Ok(real.ancestors().last().unwrap_or(&real).to_path_buf())
}

/// Writes a file through a temporary name so a half-written file never replaces a good one.
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tornamesa-tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Runs a closure when it goes out of scope.
struct OnDrop<F: Fn()>(F);

impl<F: Fn()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        self.0();
    }
}

/// Gives ids to names, case-insensitively, in first-seen order. Empty names get id 0.
#[derive(Default)]
struct Names {
    ids: HashMap<String, u32>,
    rows: Vec<(u32, String)>,
}

impl Names {
    fn id(&mut self, name: &str) -> u32 {
        let name = name.trim();
        if name.is_empty() {
            return 0;
        }
        let next = self.rows.len() as u32 + 1;
        let id = *self.ids.entry(name.to_lowercase()).or_insert(next);
        if id == next {
            self.rows.push((id, name.to_string()));
        }
        id
    }
}

pub fn prepare(opts: &Options, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<Report, String> {
    let folder = &opts.scan.folder;
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    if opts.write {
        refusal(folder)?;
    }
    prepare_unguarded(opts, progress)
}

/// [`prepare`] without the system-drive check, so tests can write to a throwaway folder.
fn prepare_unguarded(opts: &Options, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<Report, String> {
    let started = Instant::now();
    // Absolute, so a relative folder still finds its drive.
    let folder = &std::path::absolute(&opts.scan.folder).map_err(|e| e.to_string())?;
    let mode = opts.scan.mode;
    let root = drive_root(folder);
    let pioneer = root.join("PIONEER");
    let existing = has_export(&pioneer);
    if opts.write && existing && !opts.replace {
        return Err(format!(
            "{} already has a rekordbox export; preview first, then confirm replacing it",
            root.display()
        ));
    }
    if let (true, true, Some(n)) = (opts.write, existing, opts.limit) {
        return Err(format!(
            "--limit {n} would replace the whole export on {} with at most {n} tracks; run without --limit to replace it",
            root.display()
        ));
    }

    let mut files = list_files(folder);
    if let Some(n) = opts.limit {
        files.truncate(n);
    }
    let total = files.len();
    progress(0, total);

    let use_serato = mode != Mode::Auto;
    let use_rekordbox = mode == Mode::Mixed;
    let library = if use_serato { serato::read_library(&root) } else { serato::Library::default() };
    let rb: RbLibrary = match (&opts.scan.rekordbox_xml, use_rekordbox) {
        (Some(p), true) => rekordbox_xml::read(p)?,
        _ => RbLibrary::default(),
    };
    let rb_index = rb.by_name_and_size();

    let saved = beats::Saved::open(&root);
    let prepared = Prepared::open(&root);
    let done = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::<Failure>::new());
    let written = AtomicUsize::new(0);
    let bytes_written = AtomicUsize::new(0);
    let skipped = AtomicUsize::new(0);
    let date = today();
    let fail = |path: &Path, note: String| {
        let mut f = failures.lock().expect("lock");
        if f.len() < 300 {
            f.push(Failure { path: path.display().to_string(), note });
        }
    };

    let outs: Vec<Out> = files
        .par_iter()
        .filter_map(|path| {
            if opts.stop.load(Ordering::Relaxed) {
                return None;
            }
            // Counted when finished, however this closure ends.
            let _finished = OnDrop(|| progress(done.fetch_add(1, Ordering::Relaxed) + 1, total));
            if !audio::check(path).playable {
                skipped.fetch_add(1, Ordering::Relaxed);
                return None;
            }
            let rel = path.strip_prefix(&root).unwrap_or(path).to_string_lossy().replace('\\', "/");
            let player_path = format!("/{}", rel.trim_start_matches('/'));
            let key = path_key(&rel);
            let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
            let file_name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let tags = serato::read_file_tags(path).for_mode(use_serato);
            let db = library.tracks.get(&key);
            let rbt = if use_rekordbox { rb_index.get(&(file_name.to_lowercase(), size)).map(|i| &rb.tracks[*i]) } else { None };

            let known = Known {
                serato_grid: !tags.grid.is_empty(),
                serato_cues: !tags.markers.cues.is_empty() || !tags.markers.loops.is_empty(),
                rekordbox_grid: rbt.is_some_and(|t| !t.tempos.is_empty()),
                rekordbox_cues: rbt.is_some_and(|t| !t.marks.is_empty()),
            };
            let (grid_from, cues_from) = choose(mode, known);
            // Beats found earlier are used even in a preview; listening waits for a real run.
            let stamp = beats::stamp(path);
            let earlier = if opts.beats && grid_from == Source::Analysis { saved.get(&key, stamp) } else { None };
            let listen = opts.beats && opts.write && grid_from == Source::Analysis && earlier.is_none();

            let known_key = tags.key.clone().or(db.and_then(|d| d.key.clone())).or(rbt.and_then(|t| t.key.clone()));
            let tag_bpm = tags.bpm.or(db.and_then(|d| d.bpm)).or(rbt.and_then(|t| t.bpm));
            let beats_of = |heard: Option<Option<beats::Grid>>, duration_ms: u32| match grid_from {
                Source::Serato => anlz::beats_from_serato(&tags.grid, duration_ms),
                Source::Rekordbox => rbt.map(|t| anlz::beats_from_rekordbox(&t.tempos, duration_ms)).unwrap_or_default(),
                Source::Analysis => heard.flatten().map(|g| anlz::beats_from_analysis(&g.like_tag(tag_bpm), duration_ms)).unwrap_or_default(),
            };
            let cues = match cues_from {
                Some(Source::Serato) => anlz::cues_from_serato(&tags.markers.cues, &tags.markers.loops),
                Some(Source::Rekordbox) => rbt.map(|t| anlz::cues_from_rekordbox(&t.marks)).unwrap_or_default(),
                _ => Vec::new(),
            };
            let dir = anlz::analysis_dir(&player_path);
            let targets = ["ANLZ0000.DAT", "ANLZ0000.EXT"].map(|name| root.join(&dir).join(name));

            // Decoding is nearly all of the work, so it is skipped when it would only write the same again.
            let last = prepared
                .get(&key, stamp)
                .filter(|d| !listen && (known_key.is_some() || d.key.is_some()))
                .filter(|d| d.still_right(&player_path, &beats_of(earlier, d.duration_ms), &cues, &targets));
            let decoded = if last.is_some() {
                None
            } else {
                match waveform::analyse_with_sound(path, listen || known_key.is_none()) {
                    Ok(a) if a.0.duration_ms > 0 => Some(a),
                    Ok(_) => {
                        fail(path, "no audio decoded".into());
                        return None;
                    }
                    Err(e) => {
                        fail(path, e);
                        return None;
                    }
                }
            };
            let mut heard = earlier;
            if let (true, Some((_, sound))) = (listen, &decoded) {
                match beats::find(sound, &opts.stop) {
                    Ok(grid) => {
                        heard = Some(grid);
                        if let Err(e) = saved.put(&key, stamp, grid) {
                            fail(path, format!("could not save its beats: {e}"));
                        }
                    }
                    Err(_) if opts.stop.load(Ordering::Relaxed) => return None,
                    Err(e) => fail(path, e),
                }
            }
            let (duration_ms, sample_rate, bits) = match (&decoded, last) {
                (Some((a, _)), _) => (a.duration_ms, a.sample_rate, a.bits),
                (None, Some(d)) => (d.duration_ms, d.sample_rate, d.bits),
                (None, None) => return None,
            };
            // Empty: listened to, but no key to hear.
            let key_heard: Option<String> = match (&decoded, last) {
                (Some((_, sound)), _) if known_key.is_none() => Some(key::find(sound).unwrap_or_default().to_string()),
                (None, Some(d)) => d.key.clone(),
                _ => None,
            };
            let heard_key = if known_key.is_none() { key_heard.clone().filter(|k| !k.is_empty()) } else { None };
            let beats = beats_of(heard, duration_ms);
            let added = prepared.added(&key).unwrap_or(&date).to_string();
            let analyzed = last.map_or(&date, |d| &d.analyzed).clone();
            if let (true, Some((analysis, _))) = (opts.write, &decoded) {
                let waves = waveform::encode(analysis, &waveform::SCALING);
                let t = anlz::Track { player_path: &player_path, beats: &beats, cues: &cues, waveforms: &waves };
                let mut whole = true;
                for (target, bytes) in targets.iter().zip([anlz::dat(&t), anlz::ext(&t)]) {
                    match write_atomic(target, &bytes) {
                        Ok(()) => {
                            written.fetch_add(1, Ordering::Relaxed);
                            bytes_written.fetch_add(bytes.len(), Ordering::Relaxed);
                        }
                        Err(e) => {
                            whole = false;
                            fail(target, format!("could not write: {e}"));
                        }
                    }
                }
                if whole {
                    let new = New { path: &key, music: stamp, duration_ms, sample_rate, bits, key: key_heard, added: added.clone(), analyzed: analyzed.clone() };
                    if let Err(e) = prepared.put(new, &player_path, &beats, &cues, &targets) {
                        fail(path, format!("could not be remembered for next time: {e}"));
                    }
                }
            }

            let meta = read_meta(path);
            let pick = |a: &str, b: Option<&String>| if a.is_empty() { b.cloned().unwrap_or_default() } else { a.to_string() };
            let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let mut title = pick(&meta.title, db.map(|d| &d.title));
            if title.is_empty() {
                title = rbt.map(|t| t.name.clone()).filter(|n| !n.is_empty()).unwrap_or(stem);
            }
            let mut artist = pick(&meta.artist, db.map(|d| &d.artist));
            if artist.is_empty() {
                artist = rbt.map(|t| t.artist.clone()).unwrap_or_default();
            }
            let bpm = beats
                .first()
                .map(|b| b.bpm)
                .or(tag_bpm)
                .unwrap_or(0.0);
            let musical_key = known_key.or(heard_key.clone()).unwrap_or_default();
            let album_artist = if meta.album_artist.is_empty() { artist.clone() } else { meta.album_artist };
            Some(Out {
                player_path,
                key,
                name_size: (file_name.to_lowercase(), size),
                size,
                ext,
                title,
                artist,
                album: pick(&meta.album, db.map(|d| &d.album)),
                album_artist,
                genre: pick(&meta.genre, db.map(|d| &d.genre)),
                musical_key,
                year: meta.year,
                comment: meta.comment,
                bpm,
                duration_ms,
                sample_rate,
                bits,
                has_grid: !beats.is_empty(),
                key_found: heard_key.is_some(),
                listened: heard.map(|g| g.is_some()),
                cue_points: cues.len(),
                analyze_path: format!("/{dir}/ANLZ0000.DAT"),
                playlist: folder_playlist(folder, path),
                unchanged: last.is_some(),
                added,
                analyzed,
            })
        })
        .collect();

    if opts.stop.load(Ordering::Relaxed) {
        return Err("Stopped. The track list on the drive was not changed, and beats already found are kept for next time.".into());
    }

    // The database: ids in path order, shared names deduplicated.
    let (mut artists, mut genres, mut keys) = (Names::default(), Names::default(), Names::default());
    // Two artists can each have a "Greatest Hits", so an album is its name plus its artist.
    let mut album_ids: HashMap<(String, u32), u32> = HashMap::new();
    let mut albums: Vec<pdb::Album> = Vec::new();
    let mut lib = pdb::Library::default();
    let mut by_key: HashMap<&str, u32> = HashMap::new();
    let mut by_name_size: HashMap<&(String, u64), u32> = HashMap::new();
    for (i, o) in outs.iter().enumerate() {
        let id = i as u32 + 1;
        let artist_id = artists.id(&o.artist);
        let album = o.album.trim();
        let album_id = if album.is_empty() {
            0
        } else {
            let by = artists.id(&o.album_artist);
            *album_ids.entry((album.to_lowercase(), by)).or_insert_with(|| {
                let id = albums.len() as u32 + 1;
                albums.push(pdb::Album { id, name: album.to_string(), artist_id: by });
                id
            })
        };
        let seconds = o.duration_ms / 1000;
        lib.tracks.push(pdb::Track {
            id,
            title: o.title.clone(),
            artist_id,
            album_id,
            genre_id: genres.id(&o.genre),
            label_id: 0,
            key_id: keys.id(&o.musical_key),
            file_path: o.player_path.clone(),
            file_size: o.size.min(u32::MAX as u64) as u32,
            file_type: pdb::file_type(&o.ext),
            sample_rate: o.sample_rate,
            sample_depth: o.bits.unwrap_or(16) as u16,
            bitrate: if seconds > 0 { (o.size * 8 / 1000 / seconds as u64) as u32 } else { 0 },
            duration_s: seconds.min(u16::MAX as u32) as u16,
            tempo: (o.bpm * 100.0).round() as u32,
            year: o.year,
            track_number: 0,
            comment: o.comment.clone(),
            analyze_path: o.analyze_path.clone(),
            analyze_date: o.analyzed.clone(),
            date_added: o.added.clone(),
        });
        by_key.insert(o.key.as_str(), id);
        by_name_size.insert(&o.name_size, id);
    }
    lib.artists = artists.rows;
    lib.albums = albums;
    lib.genres = genres.rows;
    lib.keys = keys.rows;

    // Playlists: one folder per source, playlists inside it.
    let mut groups: Vec<(&str, Vec<(String, Vec<u32>)>)> = Vec::new();
    let kinds = tracks::playlist_kinds(mode);
    if kinds.contains(&tracks::PlaylistKind::Crate) {
        let crates = library
            .crates
            .iter()
            .map(|c| (c.name.clone(), c.tracks.iter().filter_map(|t| by_key.get(path_key(t).as_str()).copied()).collect()))
            .collect();
        groups.push(("Serato crates", crates));
    }
    if kinds.contains(&tracks::PlaylistKind::Rekordbox) && !rb.playlists.is_empty() {
        let ids: HashMap<&str, &rekordbox_xml::RbTrack> = rb.tracks.iter().map(|t| (t.id.as_str(), t)).collect();
        let lists = rb
            .playlists
            .iter()
            .map(|p| {
                let tracks = p
                    .tracks
                    .iter()
                    .filter_map(|id| ids.get(id.as_str()))
                    .filter_map(|t| {
                        let name = rekordbox_xml::file_name(&t.location).to_lowercase();
                        by_name_size.get(&(name, t.size)).copied()
                    })
                    .collect();
                (p.name.clone(), tracks)
            })
            .collect();
        groups.push(("rekordbox", lists));
    }
    if kinds.contains(&tracks::PlaylistKind::Folder) {
        let mut folders: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
        for (i, o) in outs.iter().enumerate() {
            folders.entry(o.playlist.as_str()).or_default().push(i as u32 + 1);
        }
        groups.push(("Folders", folders.into_iter().map(|(n, t)| (n.to_string(), t)).collect()));
    }
    let mut next_id = 1u32;
    let mut playlists = 0;
    for (sort, (group, lists)) in groups.into_iter().filter(|(_, l)| l.iter().any(|(_, t)| !t.is_empty())).enumerate() {
        let folder_id = next_id;
        next_id += 1;
        lib.playlists.push(pdb::PlaylistNode { id: folder_id, parent_id: 0, name: group.into(), is_folder: true, sort_order: sort as u32 });
        for (pos, (name, tracks)) in lists.into_iter().filter(|(_, t)| !t.is_empty()).enumerate() {
            lib.playlists.push(pdb::PlaylistNode { id: next_id, parent_id: folder_id, name, is_folder: false, sort_order: pos as u32 });
            lib.entries.push((next_id, tracks));
            next_id += 1;
            playlists += 1;
        }
    }

    if opts.write {
        for (name, bytes) in [("export.pdb", pdb::export_pdb(&lib)), ("exportExt.pdb", pdb::export_ext_pdb())] {
            let target = pioneer.join("rekordbox").join(name);
            write_atomic(&target, &bytes).map_err(|e| format!("could not write {}: {e}", target.display()))?;
            written.fetch_add(1, Ordering::Relaxed);
            bytes_written.fetch_add(bytes.len(), Ordering::Relaxed);
        }
    }

    let mut failures = failures.into_inner().expect("lock");
    failures.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Report {
        drive_root: root.display().to_string(),
        pioneer_dir: pioneer.display().to_string(),
        wrote: opts.write,
        replaced_export: opts.write && existing,
        tracks: outs.len(),
        unchanged: outs.iter().filter(|o| o.unchanged).count(),
        skipped_unplayable: skipped.into_inner(),
        with_grid: outs.iter().filter(|o| o.has_grid).count(),
        without_grid: outs.iter().filter(|o| !o.has_grid).count(),
        beats_found: outs.iter().filter(|o| o.listened == Some(true)).count(),
        beats_unclear: outs.iter().filter(|o| o.listened == Some(false)).count(),
        keys_found: outs.iter().filter(|o| o.key_found).count(),
        with_cues: outs.iter().filter(|o| o.cue_points > 0).count(),
        cue_points: outs.iter().map(|o| o.cue_points).sum(),
        playlists,
        files_written: written.into_inner(),
        bytes_written: bytes_written.into_inner() as u64,
        failures,
        seconds: started.elapsed().as_secs_f64(),
    })
}

pub fn summary(r: &Report) -> String {
    let verb = if r.wrote { "Prepared" } else { "Preview (nothing written)" };
    let mut s = format!(
        "{verb}: {} tracks in {:.0} s\n  beat grid: {} (no grid yet: {})\n  cues: {} tracks, {} points\n  playlists: {}\n  skipped (player can't play): {}\n",
        r.tracks, r.seconds, r.with_grid, r.without_grid, r.with_cues, r.cue_points, r.playlists, r.skipped_unplayable
    );
    if r.unchanged > 0 {
        s += &format!("  already on the drive, not changed: {}\n", r.unchanged);
    }
    if r.beats_found + r.beats_unclear > 0 {
        s += &format!("  beats found by listening: {} (no steady beat: {})\n", r.beats_found, r.beats_unclear);
    }
    if r.keys_found > 0 {
        s += &format!("  keys found by listening: {}\n", r.keys_found);
    }
    if r.wrote {
        s += &format!("  wrote {} files, {:.1} MB, to {}\n", r.files_written, r.bytes_written as f64 / 1e6, r.pioneer_dir);
    }
    if !r.failures.is_empty() {
        s += &format!("  problems: {}\n", r.failures.len());
        for f in r.failures.iter().take(10) {
            s += &format!("    {}: {}\n", f.path, f.note);
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_computed_without_a_library() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(20_434), "2025-12-12");
        assert_eq!(civil_date(11_016), "2000-02-29");
    }

    #[test]
    fn the_system_drive_is_never_written() {
        assert!(is_system_root(Path::new("/")));
        assert!(is_system_root(Path::new("C:\\")) || std::env::var("SystemDrive").is_ok_and(|d| d != "C:"));
        assert!(!is_system_root(Path::new("F:\\")));
        assert!(!is_system_root(Path::new("/Volumes/PortableSSD")));
    }

    /// Serato keeps a `_Serato_` folder in the computer's own Music folder: it must not make that
    /// folder pass for a music drive. A relative folder must not hide its drive either.
    #[test]
    fn a_serato_or_relative_folder_on_the_system_drive_is_refused() {
        let music = std::env::temp_dir().join(format!("tornamesa-guard-{}", std::process::id()));
        std::fs::create_dir_all(music.join("_Serato_")).unwrap();
        let on_system = |p: &Path| is_system_root(&volume_root(p).unwrap());
        let write = |folder: PathBuf| {
            let scan = tracks::Options { folder, mode: Mode::Auto, rekordbox_xml: None };
            prepare(&Options { scan, write: true, replace: true, limit: Some(0), beats: false, ..Default::default() }, &|_, _| {})
        };
        // Skipped where the temporary folder or the checkout is on another drive.
        if on_system(&music) {
            let e = write(music.clone()).unwrap_err();
            assert!(e.contains("computer's own drive"), "{e}");
            assert!(!music.join("PIONEER").exists());
        }
        if on_system(Path::new("src")) {
            let e = write(PathBuf::from("src")).unwrap_err();
            assert!(e.contains("computer's own drive"), "{e}");
        }
        std::fs::remove_dir_all(&music).unwrap();
    }

    #[test]
    fn names_get_shared_ids_ignoring_case() {
        let mut n = Names::default();
        assert_eq!((n.id("Daft Punk"), n.id("daft punk "), n.id(""), n.id("Justice")), (1, 1, 0, 2));
        assert_eq!(n.rows, vec![(1, "Daft Punk".to_string()), (2, "Justice".to_string())]);
    }

    fn wav(path: &Path, seconds: u32) {
        let rate = 44_100u32;
        let n = rate * seconds;
        let mut b = b"RIFF".to_vec();
        b.extend((36 + n * 2).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * 2).to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((n * 2).to_le_bytes());
        for i in 0..n {
            let v = ((i as f32 * 0.05).sin() * 8000.0) as i16;
            b.extend(v.to_le_bytes());
        }
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b).unwrap();
    }

    fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        walkdir::WalkDir::new(dir)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| (e.path().to_path_buf(), std::fs::read(e.path()).unwrap()))
            .collect()
    }

    /// Reads (album name, album artist id) and (tempo, key id) rows back with an independent reader.
    fn rows(pdb: &[u8], table: rekordcrate::pdb::PageType) -> Vec<String> {
        use binrw::BinRead;
        let mut r = std::io::Cursor::new(pdb);
        let header = rekordcrate::pdb::Header::read(&mut r).unwrap();
        let t = header.tables.iter().find(|t| t.page_type == table).unwrap();
        let pages = header.read_pages(&mut r, binrw::Endian::Little, (&t.first_page, &t.last_page)).unwrap();
        pages
            .iter()
            .filter(|p| p.has_data())
            .flat_map(|p| p.row_groups.iter().flat_map(|g| g.present_rows().map(|row| format!("{row:?}")).collect::<Vec<_>>()))
            .collect()
    }

    #[test]
    fn plain_tags_count_in_automatic_mode_and_albums_are_kept_apart() {
        use id3::TagLike;
        let drive = std::env::temp_dir().join(format!("tornamesa-tags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("_Serato_")).unwrap();
        // Same album name: two different artists, then a compilation with one album artist.
        for (file, artist, album, album_artist) in [
            ("1.wav", "Queen", "Greatest Hits", ""),
            ("2.wav", "ABBA", "Greatest Hits", ""),
            ("3.wav", "Queen", "Greatest Hits", ""),
            ("4.wav", "Uno", "Verano", "Various"),
            ("5.wav", "Dos", "Verano", "Various"),
        ] {
            let path = drive.join("Music").join(file);
            wav(&path, 1);
            let mut tag = id3::Tag::new();
            tag.set_artist(artist);
            tag.set_album(album);
            if !album_artist.is_empty() {
                tag.set_album_artist(album_artist);
            }
            tag.set_text("TBPM", "126");
            tag.set_text("TKEY", "8A");
            tag.write_to_path(&path, id3::Version::Id3v24).unwrap();
        }
        let scan = || tracks::Options { folder: drive.join("Music"), mode: Mode::Auto, rekordbox_xml: None };
        assert_eq!(tracks::scan(&scan(), &|_, _| {}).unwrap().with_key, 5);
        prepare_unguarded(&Options { scan: scan(), write: true, replace: false, limit: None, beats: false, ..Default::default() }, &|_, _| {}).unwrap();
        let pdb = std::fs::read(drive.join("PIONEER/rekordbox/export.pdb")).unwrap();
        use rekordcrate::pdb::PageType;
        let albums = rows(&pdb, PageType::Albums);
        let named = |n: &str| albums.iter().filter(|a| a.contains(n)).count();
        assert_eq!((albums.len(), named("Greatest Hits"), named("Verano")), (3, 2, 1), "{albums:?}");
        let songs = rows(&pdb, PageType::Tracks);
        assert!(songs.len() == 5 && songs.iter().all(|t| t.contains("tempo: 12600")), "{songs:?}");
        assert_eq!(rows(&pdb, PageType::Keys).len(), 1);
        std::fs::remove_dir_all(&drive).unwrap();
    }

    #[test]
    fn prepare_writes_only_pioneer_and_leaves_music_untouched() {
        let drive = std::env::temp_dir().join(format!("tornamesa-prepare-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        // A `_Serato_` folder marks the throwaway folder as the drive root, as on a real music drive.
        std::fs::create_dir_all(drive.join("_Serato_")).unwrap();
        wav(&drive.join("Music/House/one.wav"), 3);
        wav(&drive.join("Music/Techno/two.wav"), 2);
        std::fs::write(drive.join("Music/notes.txt"), "keep me").unwrap();
        let before = snapshot(&drive);
        let opts = |write, replace| Options {
            scan: tracks::Options { folder: drive.join("Music"), mode: Mode::Auto, rekordbox_xml: None },
            write,
            replace,
            limit: None,
            beats: false,
            ..Default::default()
        };
        let prepare = prepare_unguarded;

        let preview = prepare(&opts(false, false), &|_, _| {}).unwrap();
        assert_eq!((preview.tracks, preview.files_written), (2, 0));
        assert_eq!(snapshot(&drive), before, "a preview writes nothing");

        let r = prepare(&opts(true, false), &|_, _| {}).unwrap();
        assert_eq!((r.tracks, r.playlists, r.failures.len()), (2, 2, 0));
        assert_eq!(r.files_written, 2 * 2 + 2);
        let after = snapshot(&drive);
        for (path, bytes) in &before {
            assert_eq!(after.get(path), Some(bytes), "{} changed", path.display());
        }
        for path in after.keys().filter(|p| !before.contains_key(*p)) {
            let ours = path.starts_with(drive.join("PIONEER")) || *path == drive.join(".tornamesa/prepared.jsonl");
            assert!(ours, "wrote outside PIONEER: {}", path.display());
        }
        let ext_file = after
            .iter()
            .find(|(p, _)| p.to_string_lossy().ends_with("ANLZ0000.EXT"))
            .map(|(_, b)| b.clone())
            .unwrap();
        let names: Vec<String> = anlz::sections(&ext_file).iter().map(|(n, _)| String::from_utf8_lossy(n).to_string()).collect();
        assert!(names.contains(&"PWV5".to_string()), "{names:?}");

        let again = prepare(&opts(true, false), &|_, _| {});
        assert!(again.is_err(), "an existing export is not replaced without a yes");
        let limited = prepare(&Options { limit: Some(1), ..opts(true, true) }, &|_, _| {});
        assert!(limited.unwrap_err().contains("--limit 1"));
        assert_eq!(snapshot(&drive), after, "a limited run never shrinks an existing export");
        assert!(prepare(&opts(true, true), &|_, _| {}).unwrap().replaced_export);
        std::fs::remove_dir_all(&drive).unwrap();
    }

    /// Listening is opt-in, waits for a real run, fills only missing grids and is remembered.
    #[test]
    fn finds_beats_only_when_asked_and_remembers_them() {
        let drive = std::env::temp_dir().join(format!("tornamesa-listen-{}", std::process::id()));
        std::fs::create_dir_all(drive.join("_Serato_")).unwrap();
        std::fs::create_dir_all(drive.join("Music")).unwrap();
        let song = drive.join("Music/Song.wav");
        wav(&song, 25);
        let sound = crate::beats::tests::song(44_100, 25.0, 126.0, 0.4);
        let mut bytes = std::fs::read(&song).unwrap()[..44].to_vec();
        bytes.extend(sound.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32_000.0) as i16).to_le_bytes()));
        std::fs::write(&song, &bytes).unwrap();
        let run = |write, replace, beats| {
            let scan = tracks::Options { folder: drive.join("Music"), mode: Mode::Auto, rekordbox_xml: None };
            prepare_unguarded(&Options { scan, write, replace, limit: None, beats, ..Default::default() }, &|_, _| {}).unwrap()
        };
        let found = |r: &Report| (r.with_grid, r.beats_found, r.beats_unclear);

        assert_eq!(found(&run(false, false, true)), (0, 0, 0), "a preview does not listen");
        assert!(!drive.join(".tornamesa").exists() && !drive.join("PIONEER").exists());
        assert_eq!(found(&run(true, false, false)), (0, 0, 0), "off by default");
        assert!(!drive.join(".tornamesa/beats.jsonl").exists());

        assert_eq!(found(&run(true, true, true)), (1, 1, 0));
        let pdb = std::fs::read(drive.join("PIONEER/rekordbox/export.pdb")).unwrap();
        let songs = rows(&pdb, rekordcrate::pdb::PageType::Tracks);
        assert!(songs[0].contains("tempo: 12600"), "{songs:?}");
        let saved = std::fs::read(drive.join(".tornamesa/beats.jsonl")).unwrap();
        assert_eq!(found(&run(false, false, true)), (1, 1, 0), "a preview uses what is already known");
        run(true, true, true);
        assert_eq!(std::fs::read(drive.join(".tornamesa/beats.jsonl")).unwrap(), saved, "not worked out twice");
        assert_eq!(std::fs::read(&song).unwrap(), bytes, "music is only read");
        std::fs::remove_dir_all(&drive).unwrap();
    }

    /// A missing key is found from the sound; a tag's own key is kept, even when it disagrees.
    #[test]
    fn finds_missing_keys_and_keeps_tagged_ones() {
        use id3::TagLike;
        let drive = std::env::temp_dir().join(format!("tornamesa-keys-{}", std::process::id()));
        std::fs::create_dir_all(drive.join("_Serato_")).unwrap();
        std::fs::create_dir_all(drive.join("Music")).unwrap();
        // A minor: Am, Dm, Em, Am.
        let sound = crate::key::tests::chords(44_100, &[[57, 60, 64], [62, 65, 69], [64, 67, 71], [57, 60, 64]], 2);
        for name in ["Plain.wav", "Tagged.wav"] {
            let song = drive.join("Music").join(name);
            wav(&song, 8);
            let mut bytes = std::fs::read(&song).unwrap()[..44].to_vec();
            bytes.extend(sound.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32_000.0) as i16).to_le_bytes()));
            std::fs::write(&song, &bytes).unwrap();
        }
        let mut tag = id3::Tag::new();
        tag.set_text("TKEY", "Ebm");
        tag.write_to_path(drive.join("Music/Tagged.wav"), id3::Version::Id3v24).unwrap();
        let scan = tracks::Options { folder: drive.join("Music"), mode: Mode::Auto, rekordbox_xml: None };
        let report = prepare_unguarded(&Options { scan, write: true, replace: false, limit: None, beats: false, ..Default::default() }, &|_, _| {}).unwrap();
        assert_eq!((report.tracks, report.keys_found), (2, 1));
        let pdb = std::fs::read(drive.join("PIONEER/rekordbox/export.pdb")).unwrap();
        let keys = rows(&pdb, rekordcrate::pdb::PageType::Keys);
        assert!(keys.len() == 2 && keys.iter().any(|k| k.contains("\"Am\"")) && keys.iter().any(|k| k.contains("\"Ebm\"")), "{keys:?}");
        std::fs::remove_dir_all(&drive).unwrap();
    }

    /// The second run only works on what is new or different, and gives the same drive as a full one.
    #[test]
    fn a_second_run_only_does_new_and_changed_tracks() {
        let drive = std::env::temp_dir().join(format!("tornamesa-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        std::fs::create_dir_all(drive.join("_Serato_")).unwrap();
        for i in 0..3 {
            wav(&drive.join(format!("Music/{i}.wav")), 2 + i);
        }
        let run = |write| {
            let scan = tracks::Options { folder: drive.join("Music"), mode: Mode::Auto, rekordbox_xml: None };
            prepare_unguarded(&Options { scan, write, replace: true, ..Default::default() }, &|_, _| {}).unwrap()
        };
        let did = |r: &Report| (r.tracks, r.unchanged, r.files_written);
        let list = || std::fs::read(drive.join("PIONEER/rekordbox/export.pdb")).unwrap();
        let analysis = || snapshot(&drive.join("PIONEER/USBANLZ"));

        let first = run(true);
        assert_eq!(did(&first), (3, 0, 3 * 2 + 2));
        let (old_list, old_analysis) = (list(), analysis());
        assert_eq!(did(&run(false)), (3, 3, 0), "a preview knows it too");
        let second = run(true);
        assert_eq!(did(&second), (3, 3, 2));
        assert_eq!(second.keys_found, first.keys_found);
        assert!(list() == old_list && analysis() == old_analysis, "the drive is the same as after a full run");

        wav(&drive.join("Music/new.wav"), 2);
        assert_eq!(did(&run(true)), (4, 3, 2 + 2), "one new track");
        wav(&drive.join("Music/0.wav"), 5);
        assert_eq!(did(&run(true)), (4, 3, 2 + 2), "one changed track");
        // Something else wrote over an analysis file, and another one is gone.
        let full = analysis();
        let mut files = full.keys();
        std::fs::write(files.next().unwrap(), "x").unwrap();
        std::fs::remove_file(files.next_back().unwrap()).unwrap();
        assert_eq!(did(&run(true)), (4, 2, 2 * 2 + 2), "both are put right");
        assert!(analysis() == full);
        // A song that left the music folder leaves the track list; nothing is deleted.
        std::fs::remove_file(drive.join("Music/2.wav")).unwrap();
        assert_eq!(did(&run(true)), (3, 3, 2));
        assert!(analysis() == full);
        assert_eq!(rows(&list(), rekordcrate::pdb::PageType::Tracks).len(), 3);
        std::fs::remove_dir_all(&drive).unwrap();
    }

    /// Stopping keeps the drive's old track list, and the check says what a run would meet.
    #[test]
    fn a_stopped_run_keeps_the_old_export() {
        let drive = std::env::temp_dir().join(format!("tornamesa-stop-{}", std::process::id()));
        std::fs::create_dir_all(drive.join("_Serato_")).unwrap();
        std::fs::create_dir_all(drive.join("Music")).unwrap();
        for i in 0..3 {
            wav(&drive.join(format!("Music/{i}.wav")), 1);
        }
        let run = |stop_at: usize| {
            let scan = tracks::Options { folder: drive.join("Music"), mode: Mode::Auto, rekordbox_xml: None };
            let opts = Options { scan, write: true, replace: true, ..Default::default() };
            let seen = Mutex::new(Vec::new());
            let result = prepare_unguarded(&opts, &|done, _| {
                seen.lock().unwrap().push(done);
                if done >= stop_at {
                    opts.stop.store(true, Ordering::Relaxed);
                }
            });
            (result, seen.into_inner().unwrap().into_iter().max())
        };
        assert!(!check(&drive.join("Music")).unwrap().existing);
        let (stopped, _) = run(0);
        assert!(stopped.unwrap_err().starts_with("Stopped"));
        assert!(!check(&drive.join("Music")).unwrap().existing, "a stopped first run leaves no track list");

        let (full, last) = run(usize::MAX);
        assert_eq!((full.unwrap().tracks, last), (3, Some(3)), "progress reaches the end");
        let found = check(&drive.join("Music")).unwrap();
        assert!(found.existing && found.pioneer_dir.ends_with("PIONEER"));
        let list = drive.join("PIONEER/rekordbox/export.pdb");
        let before = std::fs::read(&list).unwrap();
        wav(&drive.join("Music/3.wav"), 1);
        assert!(run(1).0.is_err());
        assert_eq!(std::fs::read(&list).unwrap(), before);
        assert!(check(&drive.join("Nowhere")).is_err());
        std::fs::remove_dir_all(&drive).unwrap();
    }
}
