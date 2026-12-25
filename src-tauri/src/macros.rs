//! Macros: rearrange or rename music files, only after a preview and a yes, and with an undo.
//!
//! The rules: write down every move before the first one, never replace a file, never delete a song,
//! and keep Serato's library pointing at the songs. Everything is a rename on the same drive, so the
//! music itself is never rewritten.
use crate::{beats, library, serato, tracks};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::Manager;

const OWN: &str = ".tornamesa";
const UNKNOWN: &str = "Unknown";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Genre,
    Bpm,
    Artist,
    Year,
    Added,
    Names,
}

/// Paths relative to the drive root, with forward slashes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Move {
    pub from: String,
    pub to: String,
}

/// What is written to the drive before anything moves.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    seconds: u64,
    moves: Vec<Move>,
    #[serde(default)]
    undone: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub moves: Vec<Move>,
    /// Songs that are already in the right place.
    pub stay: usize,
    /// Songs that go to "Unknown" because nothing says where they belong.
    pub unknown: usize,
    /// The drive has a Pioneer export, which has to be made again afterwards.
    pub pioneer: bool,
    pub serato: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Done {
    pub moved: usize,
    pub failed: Vec<String>,
    /// Folders that no longer hold anything.
    pub empty: Vec<String>,
    /// Old and new place of each moved song, as full paths.
    pub paths: Vec<(String, String)>,
}

/// The preview somebody is looking at: only this can be carried out.
#[derive(Default)]
pub struct Macros(Mutex<Option<(PathBuf, PathBuf, Vec<Move>)>>);

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// A name every drive and every system accepts.
fn safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '-' } else { c }).collect();
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let s = s.trim_matches(|c: char| c == ' ' || c == '.').to_string();
    let base = s.split('.').next().unwrap_or("").to_uppercase();
    let numbered = |p: &str| base.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()));
    if s.is_empty() {
        UNKNOWN.into()
    } else if ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str()) || numbered("COM") || numbered("LPT") {
        format!("{s}_")
    } else {
        s
    }
}

/// Year and month of a moment in seconds since 1970 (Howard Hinnant's civil-from-days).
fn month(seconds: i64) -> String {
    let z = seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mp = (5 * (doe - (365 * yoe + yoe / 4 - yoe / 100)) + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}", yoe + era * 400 + (m <= 2) as i64)
}

const NOISE: [&str; 21] = [
    "official", "oficial", "officiel", "video", "vídeo", "videoclip", "audio", "lyric", "lyrics", "letra", "visualizer", "visualiser", "hd", "hq", "4k", "1080p", "720p", "320kbps",
    "kbps", "teledysk", "mv",
];
/// Words that say which version of a song it is. A bracket with one of these always stays.
const VERSION: [&str; 17] =
    ["remix", "mix", "edit", "version", "versión", "versão", "live", "bootleg", "mashup", "rework", "vip", "dub", "instrumental", "acapella", "feat", "ft", "intro"];

/// A song's file name (without extension) without the leftovers of downloading it.
pub fn clean_name(stem: &str) -> String {
    let mut s = if stem.contains(' ') { stem.to_string() } else { stem.replace('_', " ") };
    for ending in [".wmv", ".mp4", ".avi", ".mkv", ".webm", ".mp3", ".wav", ".m4a"] {
        if s.len() > ending.len() && s.is_char_boundary(s.len() - ending.len()) && s[s.len() - ending.len()..].eq_ignore_ascii_case(ending) {
            s.truncate(s.len() - ending.len());
        }
    }
    for site in ["y2mate.com - ", "y2mate.is - ", "yt1s.com - "] {
        if s.get(..site.len()).is_some_and(|p| p.eq_ignore_ascii_case(site)) {
            s.drain(..site.len());
        }
    }
    let words = |t: &str| t.to_lowercase().split(|c: char| !c.is_alphanumeric()).map(str::to_string).collect::<Vec<_>>();
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        let mut from = 0;
        while let Some(a) = s[from..].find(open).map(|i| i + from) {
            let Some(b) = s[a..].find(close).map(|i| i + a) else { break };
            let inside = words(&s[a + 1..b]);
            let has = |list: &[&str]| inside.iter().any(|w| list.contains(&w.as_str()));
            if has(&NOISE) && !has(&VERSION) {
                s.replace_range(a..b + close.len_utf8(), " ");
                from = a;
            } else {
                from = b + 1;
            }
        }
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_matches(|c: char| c == '-' || c == '_' || c == ' ' || c == '|').to_string();
    if s.is_empty() { stem.to_string() } else { s }
}

/// Spells each value the way most songs do, so "house" and "House" share a folder.
fn spelling<'a>(values: impl Iterator<Item = &'a str>) -> HashMap<String, String> {
    let mut seen: HashMap<String, BTreeMap<String, usize>> = HashMap::new();
    for v in values {
        *seen.entry(v.to_lowercase()).or_default().entry(v.to_string()).or_default() += 1;
    }
    seen.into_iter().map(|(k, all)| (k, all.into_iter().max_by_key(|(_, n)| *n).map(|x| x.0).unwrap_or_default())).collect()
}

/// The folders a song belongs in, or `None` when nothing says so.
fn place(kind: Kind, s: &library::Song) -> Option<Vec<String>> {
    let text = |t: &str| Some(t.trim()).filter(|t| !t.is_empty()).map(str::to_string);
    match kind {
        Kind::Genre => Some(vec![text(&s.genre)?, text(&s.artist).unwrap_or(UNKNOWN.into())]),
        Kind::Bpm => {
            let from = (s.bpm? / 5.0).floor() as i64 * 5;
            Some(vec![format!("{from:03}-{:03} BPM", from + 4), s.key.as_deref().and_then(text).unwrap_or("Unknown key".into())])
        }
        Kind::Artist => Some(vec![text(&s.artist)?]),
        Kind::Year => Some(vec![s.year?.to_string()]),
        Kind::Added => Some(vec![month(s.added?)]),
        Kind::Names => Some(vec![]),
    }
}

/// Works out where every song goes. Changes nothing.
pub fn plan(root: &Path, folder: &Path, songs: &[library::Song], kind: Kind) -> Preview {
    let genres = spelling(songs.iter().map(|s| s.genre.trim()));
    let artists = spelling(songs.iter().map(|s| s.artist.trim()));
    let proper = |all: &HashMap<String, String>, v: &str| all.get(&v.trim().to_lowercase()).cloned().unwrap_or_default();
    // Every name in use now counts as taken: a song never lands where another one still is.
    let mut taken: HashSet<String> = songs.iter().map(|s| rel(root, Path::new(&s.path)).to_lowercase()).collect();
    let mut out = Preview { moves: vec![], stay: 0, unknown: 0, pioneer: root.join("PIONEER").is_dir(), serato: root.join("_Serato_").is_dir() };
    for s in songs {
        let path = Path::new(&s.path);
        let song = library::Song { genre: proper(&genres, &s.genre), artist: proper(&artists, &s.artist), ..s.clone() };
        let (stem, ext) = (path.file_stem().unwrap_or_default().to_string_lossy(), path.extension().unwrap_or_default().to_string_lossy());
        let (dir, stem) = if kind == Kind::Names {
            let clean = clean_name(&stem);
            let full = if !clean.contains(" - ") && !s.artist.trim().is_empty() && !s.title.trim().is_empty() { format!("{} - {}", s.artist.trim(), clean_name(s.title.trim())) } else { clean };
            // Longer than a folder name may be, but still short enough for every player.
            (path.parent().unwrap_or(folder).to_path_buf(), if full == *stem { full } else { safe(&full) })
        } else {
            let to = place(kind, &song).unwrap_or_else(|| {
                out.unknown += 1;
                vec![UNKNOWN.into()]
            });
            (to.iter().fold(folder.to_path_buf(), |d, p| d.join(safe(p))), stem.to_string())
        };
        let from = rel(root, path);
        let name = |n: usize| if n < 2 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let first = rel(root, &dir.join(name(1)));
        if first == from {
            out.stay += 1;
            continue;
        }
        let same = first.to_lowercase() == from.to_lowercase();
        let to = (1..).map(|n| rel(root, &dir.join(name(n)))).find(|t| same || !(taken.contains(&t.to_lowercase()) || root.join(t).exists())).unwrap_or(first);
        if to.to_lowercase() == from.to_lowercase() && !same {
            out.stay += 1;
            continue;
        }
        taken.insert(to.to_lowercase());
        out.moves.push(Move { from, to });
    }
    out
}

/// Whether Serato is open: it would write its old library over ours when it closes.
fn serato_is_open() -> bool {
    let (cmd, args): (&str, &[&str]) = if cfg!(windows) { ("tasklist", &["/FO", "CSV", "/NH"]) } else { ("ps", &["-A", "-o", "comm"]) };
    let mut c = std::process::Command::new(cmd);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // no console window
    c.args(args).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("serato dj"))
}

/// Writes a file so that a power cut leaves either the old or the new one, never half of it.
fn replace(file: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let new = file.with_extension("tornamesa-new");
    let mut f = std::fs::File::create(&new)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&new, file)
}

fn crates(root: &Path) -> Vec<PathBuf> {
    let list = std::fs::read_dir(root.join("_Serato_").join("Subcrates")).into_iter().flatten().flatten();
    list.map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "crate")).collect()
}

/// Tells Serato's database and crates where the songs are now. Works everything out before writing.
fn tell_serato(root: &Path, moves: &[Move]) -> Result<(), String> {
    let to: HashMap<String, &str> = moves.iter().map(|m| (serato::path_key(&m.from), m.to.as_str())).collect();
    let mut files = vec![(root.join("_Serato_").join("database V2"), *b"pfil")];
    files.extend(crates(root).into_iter().map(|f| (f, *b"ptrk")));
    let mut write = vec![];
    for (file, field) in files {
        let Ok(old) = std::fs::read(&file) else { continue };
        let new = serato::repoint(&old, &field, &to).ok_or_else(|| format!("{} has a form Tornamesa does not know", file.display()))?;
        if new != old {
            write.push((file, new));
        }
    }
    for (file, new) in write {
        replace(&file, &new).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

fn runs(root: &Path) -> PathBuf {
    root.join(OWN).join("moves")
}

fn save(root: &Path, j: &Journal) -> Result<(), String> {
    let text = serde_json::to_vec(j).map_err(|e| e.to_string())?;
    replace(&runs(root).join(format!("{}.json", j.seconds)), &text).map_err(|e| format!("the undo list could not be saved: {e}"))
}

/// The newest run that has not been undone.
fn last(root: &Path) -> Option<Journal> {
    let list = std::fs::read_dir(runs(root)).ok()?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json"));
    list.filter_map(|e| serde_json::from_slice::<Journal>(&std::fs::read(e.path()).ok()?).ok()).filter(|j| !j.undone).max_by_key(|j| j.seconds)
}

/// Renames files one by one. Skips what cannot be done and says why.
fn carry_out(root: &Path, moves: &[Move]) -> (Vec<Move>, Vec<String>) {
    let (mut done, mut failed) = (vec![], vec![]);
    for m in moves {
        let (from, to) = (root.join(&m.from), root.join(&m.to));
        let same = m.from.to_lowercase() == m.to.to_lowercase();
        let result = if !from.is_file() {
            Err("the file is not there any more".to_string())
        } else if to.exists() && !same {
            Err("another file with that name is in the way".to_string())
        } else {
            let made = to.parent().map_or(Ok(()), std::fs::create_dir_all);
            made.and_then(|()| std::fs::rename(&from, &to)).map_err(|e| e.to_string())
        };
        match result {
            Ok(()) => done.push(m.clone()),
            Err(e) => failed.push(format!("{}: {e}", m.from)),
        }
    }
    (done, failed)
}

fn turned(moves: &[Move]) -> Vec<Move> {
    moves.iter().rev().map(|m| Move { from: m.to.clone(), to: m.from.clone() }).collect()
}

/// Moves files, then updates Serato. If Serato cannot be updated the files go back.
fn go(root: &Path, moves: &[Move]) -> Result<Done, String> {
    let serato = root.join("_Serato_").is_dir();
    if serato && serato_is_open() {
        return Err("Serato is open. Close it first, or it would forget where the songs went.".into());
    }
    let (done, failed) = carry_out(root, moves);
    if serato {
        if let Err(e) = tell_serato(root, &done) {
            let (_, stuck) = carry_out(root, &turned(&done));
            // Some files may already be changed: point them back too.
            let _ = tell_serato(root, &turned(&done));
            return Err(format!("Serato's library could not be updated ({e}), so the songs went back.{}", if stuck.is_empty() { "" } else { " Some could not go back: use Undo." }));
        }
    }
    // Beats found earlier stay known under the new name.
    let known = beats::Saved::open(root);
    for m in &done {
        let stamp = beats::stamp(&root.join(&m.to));
        let native = |p: &str| p.replace('/', std::path::MAIN_SEPARATOR_STR);
        if let Some(grid) = known.get(&native(&m.from), stamp) {
            let _ = known.put(&native(&m.to), stamp, grid);
        }
    }
    let full = |p: &str| root.join(p.replace('/', std::path::MAIN_SEPARATOR_STR)).to_string_lossy().to_string();
    let mut left: Vec<String> = done.iter().filter_map(|m| m.from.rsplit_once('/').map(|x| x.0.to_string())).collect::<HashSet<_>>().into_iter().filter(|d| is_empty(&root.join(d))).collect();
    left.sort();
    Ok(Done { moved: done.len(), failed, empty: left, paths: done.iter().map(|m| (full(&m.from), full(&m.to))).collect() })
}

/// A folder with no files anywhere inside.
fn is_empty(dir: &Path) -> bool {
    dir.is_dir() && walkdir::WalkDir::new(dir).into_iter().all(|e| e.is_ok_and(|e| e.file_type().is_dir()))
}

pub fn apply(root: &Path, moves: &[Move], seconds: u64) -> Result<Done, String> {
    if root.join("_Serato_").is_dir() {
        // A copy of Serato's files as they were, kept next to the undo list.
        let keep = runs(root).join(format!("{seconds}-serato"));
        std::fs::create_dir_all(keep.join("Subcrates")).map_err(|e| format!("no backup of Serato's library, so nothing was moved: {e}"))?;
        let mut files = vec![(root.join("_Serato_").join("database V2"), keep.join("database V2"))];
        files.extend(crates(root).into_iter().map(|f| (f.clone(), keep.join("Subcrates").join(f.file_name().unwrap_or_default()))));
        for (from, to) in files.iter().filter(|(f, _)| f.is_file()) {
            std::fs::copy(from, to).map_err(|e| format!("no backup of Serato's library, so nothing was moved: {e}"))?;
        }
    }
    std::fs::create_dir_all(runs(root)).map_err(|e| e.to_string())?;
    let mut j = Journal { seconds, moves: moves.to_vec(), undone: false };
    save(root, &j)?;
    let done = go(root, moves);
    if let Ok(d) = &done {
        // Undo must only touch what really moved.
        let full = |p: &str| root.join(p.replace('/', std::path::MAIN_SEPARATOR_STR)).to_string_lossy().to_string();
        let did: HashSet<&String> = d.paths.iter().map(|p| &p.0).collect();
        j.moves.retain(|m| did.contains(&full(&m.from)));
        save(root, &j)?;
    }
    if done.as_ref().is_ok_and(|d| d.moved == 0) || (done.is_err() && moves.iter().all(|m| root.join(&m.from).is_file())) {
        j.undone = true;
        save(root, &j)?;
    }
    done
}

pub fn undo(root: &Path) -> Result<Done, String> {
    let mut j = last(root).ok_or("there is nothing to undo")?;
    // After a power cut only some songs had moved: the others are still where they were.
    let moved: Vec<Move> = j.moves.iter().filter(|m| root.join(&m.to).is_file() && (!root.join(&m.from).exists() || m.from.to_lowercase() == m.to.to_lowercase())).cloned().collect();
    let done = go(root, &turned(&moved))?;
    if done.failed.is_empty() {
        j.undone = true;
        save(root, &j)?;
    }
    Ok(done)
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Copy {
    pub path: String,
    pub size: u64,
}
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Copies {
    /// The files are the same to the last byte; otherwise only the name and length agree.
    pub exact: bool,
    pub files: Vec<Copy>,
}

fn print(path: &Path) -> Option<u64> {
    use std::hash::Hasher;
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = std::hash::DefaultHasher::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        match f.read(&mut buf).ok()? {
            0 => return Some(h.finish()),
            n => h.write(&buf[..n]),
        }
    }
}

/// Songs that are there more than once: first the identical files, then those with the same name and length.
pub fn copies(songs: &[library::Song]) -> Vec<Copies> {
    use rayon::prelude::*;
    let files: Vec<Copy> = songs.par_iter().map(|s| Copy { path: s.path.clone(), size: std::fs::metadata(&s.path).map_or(0, |m| m.len()) }).collect();
    let mut sizes: HashMap<u64, Vec<&Copy>> = HashMap::new();
    files.iter().filter(|f| f.size > 0).for_each(|f| sizes.entry(f.size).or_default().push(f));
    let same: Vec<(u64, u64, &Copy)> = sizes.into_values().filter(|v| v.len() > 1).flatten().collect::<Vec<_>>().into_par_iter().filter_map(|f| Some((f.size, print(Path::new(&f.path))?, f))).collect();
    let mut exact: BTreeMap<(u64, u64), Vec<Copy>> = BTreeMap::new();
    same.into_iter().for_each(|(s, p, f)| exact.entry((s, p)).or_default().push(f.clone()));
    let mut out: Vec<Copies> = exact.into_values().filter(|v| v.len() > 1).map(|files| Copies { exact: true, files }).collect();

    let plain = |t: &str| clean_name(t).to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let mut names: BTreeMap<String, Vec<(Option<f64>, &Copy)>> = BTreeMap::new();
    for (s, f) in songs.iter().zip(&files) {
        let name = plain(&format!("{} {}", s.artist, s.title));
        if name.len() > 3 {
            names.entry(name).or_default().push((s.length, f));
        }
    }
    for group in names.into_values().filter(|g| g.len() > 1) {
        let near = group.iter().filter(|a| group.iter().any(|b| a.1.path != b.1.path && a.0.zip(b.0).is_none_or(|(x, y)| (x - y).abs() < 3.0)));
        let files: Vec<Copy> = near.map(|g| g.1.clone()).collect();
        let known = out.iter().any(|c| files.iter().all(|f| c.files.contains(f)));
        if files.len() > 1 && !known {
            out.push(Copies { exact: false, files });
        }
    }
    out.iter_mut().for_each(|c| c.files.sort_by(|a, b| b.size.cmp(&a.size).then(a.path.len().cmp(&b.path.len()))));
    out
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn cache(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path().app_local_data_dir().map_err(|e| e.to_string())
}

/// What Tornamesa found out about the songs moves with them.
fn followed(cache: &Path, done: Result<Done, String>) -> Result<Done, String> {
    if let Ok(d) = &done {
        crate::analyze::moved(cache, &d.paths);
    }
    done
}

async fn work<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// Shows what a macro would do. `genres` are ones the person accepted for songs without one.
#[tauri::command]
pub async fn macro_plan(app: tauri::AppHandle, state: tauri::State<'_, Macros>, folder: String, kind: Kind, genres: HashMap<String, String>) -> Result<Preview, String> {
    let cache = cache(&app)?;
    let (root, dir, preview) = work(move || {
        let dir = PathBuf::from(folder.trim());
        let root = tracks::drive_root(&dir);
        let mut songs = library::read(&dir, &|_, _| ())?.songs;
        crate::analyze::fill(&cache, &mut songs);
        library::fill_tags(&mut songs);
        songs.iter_mut().filter(|s| s.genre.trim().is_empty()).for_each(|s| s.genre = genres.get(&s.path).cloned().unwrap_or_default());
        let p = plan(&root, &dir, &songs, kind);
        Ok((root, dir, p))
    })
    .await?;
    *crate::live::lock(&state.0) = Some((root, dir, preview.moves.clone()));
    Ok(preview)
}

/// Carries out the preview that was shown last, except the songs that were left out.
#[tauri::command]
pub async fn macro_apply(app: tauri::AppHandle, state: tauri::State<'_, Macros>, without: Vec<String>) -> Result<Done, String> {
    let (root, _, mut moves) = crate::live::lock(&state.0).take().ok_or("look at the preview first")?;
    let without: HashSet<String> = without.into_iter().collect();
    moves.retain(|m| !without.contains(&m.from));
    let cache = cache(&app)?;
    work(move || followed(&cache, apply(&root, &moves, now()))).await
}

/// How many songs the last macro moved, if it can be undone.
#[tauri::command]
pub async fn macro_last(folder: String) -> Option<usize> {
    last(&tracks::drive_root(Path::new(folder.trim()))).map(|j| j.moves.len())
}

#[tauri::command]
pub async fn macro_undo(app: tauri::AppHandle, folder: String) -> Result<Done, String> {
    let cache = cache(&app)?;
    work(move || followed(&cache, undo(&tracks::drive_root(Path::new(folder.trim()))))).await
}

/// Removes folders that hold no files at all. Anything else stays.
#[tauri::command]
pub async fn macro_remove_empty(folder: String, folders: Vec<String>) -> Result<usize, String> {
    work(move || {
        let dir = PathBuf::from(folder.trim());
        let root = tracks::drive_root(&dir);
        Ok(folders.iter().filter(|f| remove_empty(&root.join(f), &dir)).count())
    })
    .await
}

fn remove_empty(target: &Path, inside: &Path) -> bool {
    let climbs = target.components().any(|c| c == std::path::Component::ParentDir);
    if climbs || target == inside || !target.starts_with(inside) || !is_empty(target) {
        return false;
    }
    // `remove_dir` refuses a folder with anything in it, so this can never take a file along.
    let all: Vec<PathBuf> = walkdir::WalkDir::new(target).contents_first(true).into_iter().flatten().map(|e| e.into_path()).collect();
    all.iter().all(|d| std::fs::remove_dir(d).is_ok())
}

#[tauri::command]
pub async fn macro_copies(folder: String) -> Result<Vec<Copies>, String> {
    work(move || Ok(copies(&library::read(Path::new(folder.trim()), &|_, _| ())?.songs))).await
}

/// Puts songs aside in Tornamesa's folder on the same drive, where they can be undone. Never deletes.
#[tauri::command]
pub async fn macro_set_aside(folder: String, paths: Vec<String>) -> Result<Done, String> {
    work(move || {
        let dir = PathBuf::from(folder.trim());
        let root = tracks::drive_root(&dir);
        let at = now();
        let inside = |p: &&String| Path::new(p).starts_with(&dir) && !Path::new(p).components().any(|c| c == std::path::Component::ParentDir);
        let moves: Vec<Move> = paths.iter().filter(inside).map(|p| rel(&root, Path::new(p))).map(|from| Move { to: format!("{OWN}/set-aside/{at}/{from}"), from }).collect();
        apply(&root, &moves, at)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(path: &Path, artist: &str, title: &str, genre: &str, bpm: Option<f64>) -> library::Song {
        library::Song { path: path.to_string_lossy().into(), title: title.into(), artist: artist.into(), bpm, key: None, length: None, genre: genre.into(), year: Some(2020), added: Some(1_642_587_225) }
    }

    struct Drive(PathBuf);
    impl Drive {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("tornamesa-macros-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("_Serato_/Subcrates")).unwrap();
            std::fs::create_dir_all(root.join("Music/old")).unwrap();
            for (f, data) in [("a.mp3", "one"), ("b.mp3", "two"), ("notes.txt", "mine")] {
                std::fs::write(root.join("Music/old").join(f), data).unwrap();
            }
            std::fs::write(root.join("_Serato_/database V2"), serato::tests::database_with("Music/old/a.mp3", "120.00", "Am")).unwrap();
            std::fs::write(root.join("_Serato_/Subcrates/Party.crate"), serato::tests::crate_with(&["Music/old/b.mp3", "Music/old/a.mp3"])).unwrap();
            Drive(root)
        }
        fn songs(&self) -> Vec<library::Song> {
            vec![song(&self.0.join("Music/old/a.mp3"), "Ana", "A", "House", Some(124.0)), song(&self.0.join("Music/old/b.mp3"), "", "B", "", None)]
        }
        fn read(&self, p: &str) -> String {
            std::fs::read_to_string(self.0.join(p)).unwrap_or_default()
        }
        fn crate_paths(&self) -> Vec<String> {
            serato::parse_crate(&std::fs::read(self.0.join("_Serato_/Subcrates/Party.crate")).unwrap())
        }
    }
    impl Drop for Drive {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn names_lose_the_leftovers_and_keep_the_version() {
        for (from, to) in [
            ("Kapo - ALOH ALOH (Video Oficial)", "Kapo - ALOH ALOH"),
            ("Song [Official Music Video] [HD]", "Song"),
            ("Artist - Song (Extended Mix)", "Artist - Song (Extended Mix)"),
            ("Artist - Song (Official Remix)", "Artist - Song (Official Remix)"),
            ("Artist - Song (feat. Ana) (Lyrics)", "Artist - Song (feat. Ana)"),
            ("Artist_-_Song", "Artist - Song"),
            ("Hector - Reconquista.wmv", "Hector - Reconquista"),
            ("Broken (Official Video", "Broken (Official Video"),
            ("(Official Video)", "(Official Video)"),
        ] {
            assert_eq!(clean_name(from), to);
        }
    }

    #[test]
    fn folder_names_work_on_every_drive() {
        assert_eq!((safe("AC/DC"), safe("Who?  Me. "), safe("con"), safe("..")), ("AC-DC".into(), "Who- Me".into(), "con_".into(), UNKNOWN.into()));
        assert_eq!((month(0), month(1_642_587_225), month(951_782_400)), ("1970-01".into(), "2022-01".into(), "2000-02".into()));
    }

    #[test]
    fn songs_go_to_their_folders_and_come_back() {
        let d = Drive::new("round");
        let before = (std::fs::read(d.0.join("_Serato_/database V2")).unwrap(), d.crate_paths());
        let p = plan(&d.0, &d.0.join("Music"), &d.songs(), Kind::Genre);
        assert_eq!(p.moves.iter().map(|m| m.to.as_str()).collect::<Vec<_>>(), ["Music/House/Ana/a.mp3", "Music/Unknown/b.mp3"]);
        assert_eq!((p.unknown, p.serato, d.read("Music/old/a.mp3").as_str()), (1, true, "one"), "a preview changes nothing");

        let done = apply(&d.0, &p.moves, 5).unwrap();
        assert_eq!((done.moved, done.failed.len(), done.empty.len()), (2, 0, 0), "the old folder still has the notes");
        assert_eq!((d.read("Music/House/Ana/a.mp3").as_str(), d.read("Music/Unknown/b.mp3").as_str(), d.read("Music/old/notes.txt").as_str()), ("one", "two", "mine"));
        assert_eq!(d.crate_paths(), ["Music/Unknown/b.mp3", "Music/House/Ana/a.mp3"], "same order, new places");
        let lib = serato::read_library(&d.0);
        assert_eq!(lib.tracks["music/house/ana/a.mp3"].bpm, Some(120.0));
        assert_eq!(std::fs::read(d.0.join(".tornamesa/moves/5-serato/database V2")).unwrap(), before.0);

        assert_eq!(undo(&d.0).unwrap().moved, 2);
        assert_eq!((d.read("Music/old/a.mp3").as_str(), d.crate_paths()), ("one", before.1));
        assert_eq!(std::fs::read(d.0.join("_Serato_/database V2")).unwrap(), before.0, "to the last byte");
        assert!(undo(&d.0).is_err(), "only once");
    }

    #[test]
    fn no_file_is_ever_replaced() {
        let d = Drive::new("clash");
        std::fs::create_dir_all(d.0.join("Music/House/Ana")).unwrap();
        std::fs::write(d.0.join("Music/House/Ana/a.mp3"), "other").unwrap();
        let p = plan(&d.0, &d.0.join("Music"), &d.songs(), Kind::Genre);
        assert_eq!(p.moves[0].to, "Music/House/Ana/a (2).mp3");
        // A file that turns up after the preview.
        std::fs::write(d.0.join("Music/House/Ana/a (2).mp3"), "new").unwrap();
        let done = apply(&d.0, &p.moves, 6).unwrap();
        assert_eq!((done.moved, done.failed.len()), (1, 1));
        assert_eq!((d.read("Music/House/Ana/a (2).mp3").as_str(), d.read("Music/old/a.mp3").as_str()), ("new", "one"));
        assert_eq!(d.crate_paths(), ["Music/Unknown/b.mp3", "Music/old/a.mp3"], "only what really moved");
        assert_eq!(undo(&d.0).unwrap().moved, 1);
        assert_eq!(d.read("Music/House/Ana/a (2).mp3"), "new");
    }

    #[test]
    fn a_run_cut_off_halfway_can_be_undone() {
        let d = Drive::new("cut");
        let p = plan(&d.0, &d.0.join("Music"), &d.songs(), Kind::Artist);
        std::fs::create_dir_all(runs(&d.0)).unwrap();
        save(&d.0, &Journal { seconds: 7, moves: p.moves.clone(), undone: false }).unwrap();
        carry_out(&d.0, &p.moves[..1]);
        assert_eq!(undo(&d.0).unwrap().moved, 1);
        assert_eq!((d.read("Music/old/a.mp3").as_str(), d.read("Music/old/b.mp3").as_str()), ("one", "two"));
    }

    #[test]
    fn an_unknown_serato_file_stops_everything() {
        let d = Drive::new("strange");
        std::fs::write(d.0.join("_Serato_/Subcrates/Party.crate"), b"vrsn\0\0\xff\xffshort").unwrap();
        let p = plan(&d.0, &d.0.join("Music"), &d.songs(), Kind::Genre);
        assert!(apply(&d.0, &p.moves, 8).unwrap_err().contains("went back"));
        assert_eq!((d.read("Music/old/a.mp3").as_str(), last(&d.0).is_none()), ("one", true));
    }

    #[test]
    fn only_really_empty_folders_are_removed() {
        let d = Drive::new("empty");
        std::fs::create_dir_all(d.0.join("Music/gone/deep")).unwrap();
        let music = d.0.join("Music");
        assert!(remove_empty(&music.join("gone"), &music) && !music.join("gone").exists());
        assert!(!remove_empty(&music.join("old"), &music) && !remove_empty(&music, &music) && !remove_empty(&music.join("../_Serato_"), &music));
        assert_eq!(d.read("Music/old/notes.txt"), "mine");
    }

    #[test]
    fn copies_are_found_by_content_and_by_name() {
        let d = Drive::new("copies");
        let at = |f: &str, data: &str| {
            std::fs::write(d.0.join("Music").join(f), data).unwrap();
            d.0.join("Music").join(f)
        };
        let songs = [
            song(&at("1.mp3", "same!"), "X", "One", "", None),
            song(&at("2.mp3", "same!"), "Y", "Two", "", None),
            song(&at("3.mp3", "short"), "Ana", "Song (Official Video)", "", None),
            song(&at("4.mp3", "longer"), "ana", "Song", "", None),
            song(&at("5.mp3", "remixed"), "Ana", "Song (Remix)", "", None),
        ];
        let c = copies(&songs);
        let names = |c: &Copies| c.files.iter().map(|f| f.path.chars().rev().nth(4).unwrap()).collect::<String>();
        assert_eq!(c.iter().map(|c| (c.exact, names(c))).collect::<Vec<_>>(), [(true, "12".to_string()), (false, "43".to_string())], "the bigger file first");
    }
}
