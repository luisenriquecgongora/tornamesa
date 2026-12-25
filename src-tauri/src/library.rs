//! The track list for playing: every song in a folder, with what Serato or the file's tags say.
use crate::{serato, tracks};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Song {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    /// Seconds, when Serato knows it.
    pub length: Option<f64>,
    pub genre: String,
    pub year: Option<i32>,
    /// Seconds since 1970, when Serato knows it.
    pub added: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct List {
    pub name: String,
    pub kind: tracks::PlaylistKind,
    /// Positions in `songs`.
    pub songs: Vec<usize>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    pub songs: Vec<Song>,
    pub lists: Vec<List>,
}

/// Title and artist from the file name, for songs without tags: "Artist - Title".
fn from_name(path: &Path) -> (String, String) {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    match stem.split_once(" - ") {
        Some((artist, title)) => (title.trim().into(), artist.trim().into()),
        None => (stem.trim().into(), String::new()),
    }
}

/// YouTube calls an artist's own channel "Name - Topic".
fn without_channel(artist: &str) -> &str {
    artist.strip_suffix(" - Topic").map_or(artist, str::trim)
}

/// Genre, year and date from the files themselves, for songs Serato says nothing about.
/// Opens those files, so it is only for macros, which need it.
pub fn fill_tags(songs: &mut [Song]) {
    use id3::TagLike;
    songs.par_iter_mut().for_each(|s| {
        if s.genre.is_empty() || s.year.is_none() {
            let tag = id3::Tag::read_from_path(&s.path).unwrap_or_default();
            if s.genre.is_empty() {
                s.genre = tag.genre_parsed().map(|g| g.trim().to_string()).unwrap_or_default();
            }
            s.year = s.year.or_else(|| ["TDRC", "TYER", "TDRL"].iter().find_map(|id| serato::year(tag.get(id)?.content().text()?)));
        }
        if s.added.is_none() {
            let time = std::fs::metadata(&s.path).ok().and_then(|m| m.created().or_else(|_| m.modified()).ok());
            s.added = time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
        }
    });
}

pub fn read(folder: &Path, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<Library, String> {
    if !folder.is_dir() {
        return Err(format!("{} is not a folder", folder.display()));
    }
    let root = tracks::drive_root(folder);
    let serato = serato::read_library(&root);
    let files = tracks::list_files(folder);
    let done = AtomicUsize::new(0);
    let found: Vec<(String, Song)> = files
        .par_iter()
        .map(|path| {
            let key = serato::path_key(&path.strip_prefix(&root).unwrap_or(path).to_string_lossy());
            let known = serato.tracks.get(&key);
            let (mut title, mut artist, mut bpm, mut tone) = known.map(|k| (k.title.clone(), k.artist.clone(), k.bpm, k.key.clone())).unwrap_or_default();
            // Opening every file is slow, so only for what Serato does not know.
            if title.is_empty() || bpm.is_none() {
                use id3::TagLike;
                let tag = id3::Tag::read_from_path(path).unwrap_or_default();
                let text = |id: &str| tag.get(id).and_then(|f| f.content().text()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                if title.is_empty() {
                    title = text("TIT2").unwrap_or_default();
                    artist = text("TPE1").unwrap_or(artist);
                }
                bpm = bpm.or_else(|| text("TBPM")?.parse().ok()).filter(|b| *b > 0.0);
                tone = tone.or_else(|| text("TKEY"));
            }
            if title.is_empty() {
                let (t, a) = from_name(path);
                title = t;
                artist = if artist.is_empty() { a } else { artist };
            }
            // Without an artist the title is often the whole file name.
            if artist.is_empty() {
                if let Some((a, t)) = title.split_once(" - ").map(|(a, t)| (a.trim().to_string(), t.trim().to_string())).filter(|(a, t)| !a.is_empty() && !t.is_empty()) {
                    (artist, title) = (a, t);
                }
            }
            let artist = without_channel(&artist).to_string();
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n % 100 == 0 || n == files.len() {
                progress(n, files.len());
            }
            (key, Song { path: path.to_string_lossy().into(), title, artist, bpm, key: tone.filter(|k| !k.is_empty()), length: known.and_then(|k| k.length), genre: known.map(|k| k.genre.trim().to_string()).unwrap_or_default(), year: known.and_then(|k| k.year), added: known.and_then(|k| k.added) })
        })
        .collect();

    let at: HashMap<&str, usize> = found.iter().enumerate().map(|(i, (k, _))| (k.as_str(), i)).collect();
    let mut lists: Vec<List> = serato
        .crates
        .iter()
        .map(|c| List { name: c.name.clone(), kind: tracks::PlaylistKind::Crate, songs: c.tracks.iter().filter_map(|t| at.get(serato::path_key(t).as_str()).copied()).collect() })
        .filter(|l| !l.songs.is_empty())
        .collect();
    let mut folders: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, path) in files.iter().enumerate() {
        folders.entry(tracks::folder_playlist(folder, path)).or_default().push(i);
    }
    lists.extend(folders.into_iter().map(|(name, songs)| List { name, kind: tracks::PlaylistKind::Folder, songs }));
    Ok(Library { songs: found.into_iter().map(|(_, s)| s).collect(), lists })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_youtube_channel_is_the_artist() {
        assert_eq!(["Minor P - Topic", "Topic", "Hot Topic"].map(without_channel), ["Minor P", "Topic", "Hot Topic"]);
    }

    #[test]
    fn songs_come_with_serato_data_or_their_file_name() {
        let root = std::env::temp_dir().join(format!("tornamesa-library-{}", std::process::id()));
        std::fs::create_dir_all(root.join("_Serato_")).unwrap();
        std::fs::create_dir_all(root.join("Music").join("House")).unwrap();
        std::fs::write(root.join("Music/House/A Name - A Song.mp3"), b"").unwrap();
        std::fs::write(root.join("Music/b.mp3"), b"").unwrap();
        std::fs::write(root.join("_Serato_/database V2"), serato::tests::database_with("Music/b.mp3", "124.00", "Am")).unwrap();
        let lib = read(&root.join("Music"), &|_, _| ()).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        let a = lib.songs.iter().find(|s| s.path.ends_with("Song.mp3")).unwrap();
        assert_eq!((a.title.as_str(), a.artist.as_str(), a.bpm), ("A Song", "A Name", None));
        let b = lib.songs.iter().find(|s| s.path.ends_with("b.mp3")).unwrap();
        assert_eq!((b.bpm, b.key.as_deref()), (Some(124.0), Some("Am")));
        assert_eq!(lib.lists.iter().map(|l| (l.name.as_str(), l.songs.len())).collect::<Vec<_>>(), [("House", 1), ("Music", 1)]);
    }
}
