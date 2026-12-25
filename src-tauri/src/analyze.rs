//! "Analyze everything": finds beat and key of every song that has none, and remembers them in the
//! app's own folder. Waits while a deck plays, so it never takes power from the music.
use crate::live::{lock, Live};
use crate::{beats, key, library};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::sync::Mutex;
use tauri::{Emitter, Manager};

#[derive(Default)]
pub struct Analyze(Mutex<Option<Arc<AtomicBool>>>);

/// Keys found by listening, by full path. An empty key means none was clear.
#[derive(Default, Serialize, Deserialize)]
struct Keys(HashMap<String, (u64, u64, String)>);

impl Keys {
    fn file(cache: &Path) -> PathBuf {
        cache.join("keys.json")
    }
    fn open(cache: &Path) -> Self {
        std::fs::read(Self::file(cache)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self, cache: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(cache)?;
        let new = cache.join("keys.new");
        std::fs::write(&new, serde_json::to_vec(self)?)?;
        std::fs::rename(new, Self::file(cache))
    }
    fn get(&self, path: &str, stamp: (u64, u64)) -> Option<&str> {
        self.0.get(path).filter(|k| (k.0, k.1) == stamp).map(|k| k.2.as_str())
    }
}

/// Adds what was found earlier to songs that say nothing themselves.
pub fn fill(cache: &Path, songs: &mut [library::Song]) {
    let (beats, keys) = (beats::Saved::open(cache), Keys::open(cache));
    for s in songs.iter_mut().filter(|s| s.bpm.is_none() || s.key.is_none()) {
        let stamp = beats::stamp(Path::new(&s.path));
        if s.bpm.is_none() {
            s.bpm = beats.get(&s.path, stamp).flatten().map(|g| (g.bpm * 10.0).round() / 10.0);
        }
        if s.key.is_none() {
            s.key = keys.get(&s.path, stamp).filter(|k| !k.is_empty()).map(str::to_string);
        }
    }
}

/// Songs moved: what is known about them moves along.
pub fn moved(cache: &Path, paths: &[(String, String)]) {
    let (beats, mut keys) = (beats::Saved::open(cache), Keys::open(cache));
    for (from, to) in paths {
        let stamp = beats::stamp(Path::new(to));
        if let Some(grid) = beats.get(from, stamp) {
            let _ = beats.put(to, stamp, grid);
        }
        if let Some(k) = keys.0.remove(from) {
            keys.0.insert(to.clone(), k);
        }
    }
    let _ = keys.save(cache);
}

#[derive(Clone, Serialize)]
struct Progress {
    done: usize,
    total: usize,
    waiting: bool,
    finished: bool,
}

/// Starts looking, or stops when `folder` is empty. Progress comes as `analyze` events.
#[tauri::command]
pub async fn analyze_all(app: tauri::AppHandle, state: tauri::State<'_, Analyze>, folder: String) -> Result<(), String> {
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(old) = lock(&state.0).replace(stop.clone()) {
        old.store(true, Relaxed);
    }
    if folder.trim().is_empty() {
        return Ok(());
    }
    let cache = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    std::thread::Builder::new().name("analyze".into()).spawn(move || run(&app, &cache, Path::new(folder.trim()), &stop)).map(drop).map_err(|e| e.to_string())
}

fn run(app: &tauri::AppHandle, cache: &Path, folder: &Path, stop: &AtomicBool) {
    let mut songs = library::read(folder, &|_, _| ()).map(|l| l.songs).unwrap_or_default();
    fill(cache, &mut songs);
    let (beats, mut keys) = (beats::Saved::open(cache), Keys::open(cache));
    let need: Vec<(library::Song, (u64, u64))> = songs
        .into_iter()
        .map(|s| (beats::stamp(Path::new(&s.path)), s))
        .filter(|(at, s)| (s.bpm.is_none() && beats.get(&s.path, *at).is_none()) || (s.key.is_none() && keys.get(&s.path, *at).is_none()))
        .map(|(at, s)| (s, at))
        .collect();
    let tell = |done: usize, waiting, finished| drop(app.emit("analyze", Progress { done, total: need.len(), waiting, finished }));
    tell(0, false, need.is_empty());
    for (i, (s, stamp)) in need.iter().enumerate() {
        while crate::live::playing(&app.state::<Live>()) && !stop.load(Relaxed) {
            tell(i, true, false);
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        if stop.load(Relaxed) {
            return tell(i, false, true);
        }
        // A file that cannot be read is skipped: the song list already shows it without a tempo.
        if let Ok((rate, sound)) = tornamesa_live::load::decode(Path::new(&s.path)) {
            let mut r = beats::Resampler::new(rate);
            sound.iter().for_each(|f| r.push((f[0] as f32 + f[1] as f32) / 65_536.0));
            drop(sound);
            let x = r.finish();
            if s.key.is_none() {
                keys.0.insert(s.path.clone(), (stamp.0, stamp.1, key::find(&x).unwrap_or_default().to_string()));
                let _ = keys.save(cache);
            }
            if s.bpm.is_none() {
                if let Ok(grid) = beats::find(&x, stop) {
                    let _ = beats.put(&s.path, *stamp, grid);
                }
            }
        }
        tell(i + 1, false, i + 1 == need.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn found_keys_follow_a_song_that_moves() {
        let dir = std::env::temp_dir().join(format!("tornamesa-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.mp3").to_string_lossy().to_string(), dir.join("b.mp3").to_string_lossy().to_string());
        std::fs::write(&a, "x").unwrap();
        let stamp = beats::stamp(Path::new(&a));
        Keys(HashMap::from([(a.clone(), (stamp.0, stamp.1, "Am".to_string()))])).save(&dir).unwrap();
        std::fs::rename(&a, &b).unwrap();
        moved(&dir, &[(a.clone(), b.clone())]);
        let song = |path: &str| library::Song { path: path.into(), title: String::new(), artist: String::new(), bpm: Some(1.0), key: None, length: None, genre: String::new(), year: None, added: None };
        let mut songs = [song(&b)];
        fill(&dir, &mut songs);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(songs[0].key.as_deref(), Some("Am"));
    }
}
