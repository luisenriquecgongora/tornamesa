//! What Prepare wrote for each track, kept on the music drive in `.tornamesa/prepared.jsonl`, so the
//! next run only works on new and changed tracks. A line is trusted only while the music file, its
//! grid and cues, and the analysis files on the drive are all the same as when it was written.

use crate::anlz::{Beat, CuePoint};
use crate::beats::stamp;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Raise it when `anlz.rs` or `waveform.rs` write something different, so every track is done again.
const VERSION: u32 = 1;

/// One track as it was written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Done {
    v: u32,
    path: String,
    /// Size and time of the music file.
    music: (u64, u64),
    pub duration_ms: u32,
    pub sample_rate: u32,
    pub bits: Option<u32>,
    /// The key found by listening; empty when there was none to hear, `None` when never listened to.
    pub key: Option<String>,
    /// The day it was first put on the drive.
    pub added: String,
    pub analyzed: String,
    /// The grid and cues that were written.
    content: u64,
    /// Size and time of each analysis file.
    files: Vec<(u64, u64)>,
}

/// A track to remember, before its files are looked at.
pub struct New<'a> {
    pub path: &'a str,
    pub music: (u64, u64),
    pub duration_ms: u32,
    pub sample_rate: u32,
    pub bits: Option<u32>,
    pub key: Option<String>,
    pub added: String,
    pub analyzed: String,
}

/// A number that changes when the grid or a cue does.
fn content(player_path: &str, beats: &[Beat], cues: &[CuePoint]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    player_path.hash(&mut h);
    for b in beats {
        (b.number, b.bpm.to_bits(), b.time_ms).hash(&mut h);
    }
    for c in cues {
        (c.hot_cue, c.time_ms, c.loop_end_ms, c.rgb, &c.comment).hash(&mut h);
    }
    h.finish()
}

impl Done {
    /// Whether the analysis files on the drive are still the ones this grid and these cues gave.
    pub fn still_right(&self, player_path: &str, beats: &[Beat], cues: &[CuePoint], files: &[PathBuf]) -> bool {
        self.content == content(player_path, beats, cues) && self.files.iter().all(|f| f.0 > 0) && self.files == files.iter().map(|f| stamp(f)).collect::<Vec<_>>()
    }
}

pub struct Prepared {
    file: PathBuf,
    known: HashMap<String, Done>,
    out: Mutex<Option<std::fs::File>>,
}

impl Prepared {
    pub fn open(drive: &Path) -> Prepared {
        let file = drive.join(".tornamesa").join("prepared.jsonl");
        // Unreadable lines (a run cut off while writing) only mean that track is done again.
        let known = std::fs::read(&file)
            .map(|b| String::from_utf8_lossy(&b).lines().filter_map(|l| serde_json::from_str::<Done>(l).ok()).map(|d| (d.path.clone(), d)).collect())
            .unwrap_or_default();
        Prepared { file, known, out: Mutex::new(None) }
    }

    /// What is known about a music file, if it has not changed since.
    pub fn get(&self, path: &str, music: (u64, u64)) -> Option<&Done> {
        self.known.get(path).filter(|d| d.v == VERSION && d.music == music)
    }

    /// The day a track first came to the drive, even when its file has changed since.
    pub fn added(&self, path: &str) -> Option<&str> {
        self.known.get(path).map(|d| d.added.as_str())
    }

    pub fn put(&self, new: New, player_path: &str, beats: &[Beat], cues: &[CuePoint], files: &[PathBuf]) -> std::io::Result<()> {
        let New { path, music, duration_ms, sample_rate, bits, key, added, analyzed } = new;
        let files = files.iter().map(|f| stamp(f)).collect();
        let content = content(player_path, beats, cues);
        let line = serde_json::to_string(&Done { v: VERSION, path: path.into(), music, duration_ms, sample_rate, bits, key, added, analyzed, content, files })?;
        let mut out = self.out.lock().expect("lock");
        if out.is_none() {
            std::fs::create_dir_all(self.file.parent().expect("has a folder"))?;
            *out = Some(std::fs::OpenOptions::new().create(true).append(true).open(&self.file)?);
        }
        // The line break comes first, so a line cut off earlier cannot spoil this one.
        out.as_mut().expect("opened above").write_all(format!("\n{line}").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_grid_cue_or_name_is_noticed() {
        let beat = Beat { number: 1, bpm: 120.0, time_ms: 5 };
        let cue = CuePoint { hot_cue: 1, time_ms: 5, loop_end_ms: None, rgb: None, comment: "Drop".into() };
        let first = content("/a.mp3", &[beat], &[cue.clone()]);
        assert_eq!(first, content("/a.mp3", &[beat], &[cue.clone()]));
        let others = [
            content("/b.mp3", &[beat], &[cue.clone()]),
            content("/a.mp3", &[Beat { bpm: 120.01, ..beat }], &[cue.clone()]),
            content("/a.mp3", &[beat], &[CuePoint { rgb: Some([255, 0, 0]), ..cue.clone() }]),
            content("/a.mp3", &[beat], &[CuePoint { comment: "Break".into(), ..cue }]),
            content("/a.mp3", &[beat], &[]),
        ];
        assert!(others.iter().all(|o| *o != first), "{others:?}");
    }
}
