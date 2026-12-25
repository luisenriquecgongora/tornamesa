//! Read-only rekordbox data from its XML export (rekordbox: File > Export Collection in xml format).
//! The XML is rekordbox's documented interchange format, so Tornamesa never has to open the
//! encrypted `master.db`. Tracks are matched to files on the drive by file name and size, because
//! the music has usually moved since rekordbox analysed it.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tempo {
    pub start_s: f64,
    pub bpm: f64,
    /// Beat number in the bar (1-4) at `start_s`.
    pub beat: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mark {
    pub name: String,
    /// 0 cue, 4 loop (rekordbox POSITION_MARK Type).
    pub kind: u8,
    pub start_s: f64,
    pub end_s: Option<f64>,
    /// -1 memory cue, 0.. hot cue A, B, ...
    pub num: i32,
    /// Hot cue colour; memory cues have none.
    pub rgb: Option<[u8; 3]>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RbTrack {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub location: String,
    pub size: u64,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub tempos: Vec<Tempo>,
    pub marks: Vec<Mark>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RbPlaylist {
    pub name: String,
    /// Track ids, in playlist order.
    pub tracks: Vec<String>,
}

#[derive(Debug, Default)]
pub struct RbLibrary {
    pub tracks: Vec<RbTrack>,
    pub playlists: Vec<RbPlaylist>,
}

impl RbLibrary {
    /// Index for matching a file on the drive: (lower-case file name, size in bytes).
    pub fn by_name_and_size(&self) -> HashMap<(String, u64), usize> {
        self.tracks
            .iter()
            .enumerate()
            .map(|(i, t)| ((file_name(&t.location).to_lowercase(), t.size), i))
            .collect()
    }
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let ent = &tail[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// `file://localhost/C:/Music/A%20B.mp3` -> `C:/Music/A B.mp3`.
pub fn location_to_path(loc: &str) -> String {
    let s = loc.strip_prefix("file://localhost").or_else(|| loc.strip_prefix("file://")).unwrap_or(loc);
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let p = String::from_utf8_lossy(&out).to_string();
    // A Windows path keeps its drive letter without the leading slash.
    match p.as_bytes() {
        [b'/', _, b':', ..] => p[1..].to_string(),
        _ => p,
    }
}

fn attrs(e: &BytesStart) -> HashMap<String, String> {
    e.attributes()
        .flatten()
        .map(|a| {
            let k = a.key.as_ref().to_string();
            (k, unescape(&a.value))
        })
        .collect()
}

fn num(a: &HashMap<String, String>, k: &str) -> Option<f64> {
    a.get(k).and_then(|v| v.trim().parse::<f64>().ok())
}

/// Reads the XML file at `path`; the error says which file and what to do.
pub fn read(path: &std::path::Path) -> Result<RbLibrary, String> {
    let xml = std::fs::read_to_string(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    parse(&xml).map_err(|e| format!("{}: {e}", path.display()))
}

/// Fails on anything but a complete rekordbox export: half a library must not pass for a whole one.
pub fn parse(xml: &str) -> Result<RbLibrary, String> {
    let mut complete = false;
    let mut reader = Reader::from_str(xml);
    let mut lib = RbLibrary::default();
    let mut in_collection = false;
    let mut current: Option<RbTrack> = None;
    let mut nodes: Vec<(String, bool)> = Vec::new(); // (name, is playlist)
    let mut open_playlist: Option<RbPlaylist> = None;
    loop {
        let ev = match reader.read_event() {
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("damaged rekordbox XML ({e}); export it from rekordbox again")),
            Ok(ev) => ev,
        };
        let (e, empty) = match &ev {
            Event::Start(e) => (Some(e.clone()), false),
            Event::Empty(e) => (Some(e.clone()), true),
            Event::End(end) => {
                match end.name().as_ref() {
                    "DJ_PLAYLISTS" => complete = true,
                    "COLLECTION" => in_collection = false,
                    "TRACK" if in_collection => {
                        if let Some(t) = current.take() {
                            lib.tracks.push(t);
                        }
                    }
                    "NODE" => {
                        if let Some((_, true)) = nodes.pop() {
                            if let Some(p) = open_playlist.take() {
                                lib.playlists.push(p);
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            _ => continue,
        };
        let Some(e) = e else { continue };
        let a = attrs(&e);
        match e.name().as_ref() {
            "COLLECTION" => in_collection = !empty,
            "TRACK" if in_collection => {
                let t = RbTrack {
                    id: a.get("TrackID").cloned().unwrap_or_default(),
                    name: a.get("Name").cloned().unwrap_or_default(),
                    artist: a.get("Artist").cloned().unwrap_or_default(),
                    location: location_to_path(a.get("Location").map(String::as_str).unwrap_or_default()),
                    size: num(&a, "Size").unwrap_or(0.0) as u64,
                    bpm: num(&a, "AverageBpm").filter(|b| *b > 0.0),
                    key: a.get("Tonality").cloned().filter(|k| !k.is_empty()),
                    ..Default::default()
                };
                if empty {
                    lib.tracks.push(t);
                } else {
                    current = Some(t);
                }
            }
            "TEMPO" => {
                if let Some(t) = current.as_mut() {
                    if let (Some(start_s), Some(bpm)) = (num(&a, "Inizio"), num(&a, "Bpm")) {
                        t.tempos.push(Tempo { start_s, bpm, beat: num(&a, "Battito").unwrap_or(1.0) as u8 });
                    }
                }
            }
            "POSITION_MARK" => {
                if let Some(t) = current.as_mut() {
                    if let Some(start_s) = num(&a, "Start") {
                        t.marks.push(Mark {
                            name: a.get("Name").cloned().unwrap_or_default(),
                            kind: num(&a, "Type").unwrap_or(0.0) as u8,
                            start_s,
                            end_s: num(&a, "End"),
                            num: num(&a, "Num").unwrap_or(-1.0) as i32,
                            rgb: match (num(&a, "Red"), num(&a, "Green"), num(&a, "Blue")) {
                                (Some(r), Some(g), Some(b)) => Some([r as u8, g as u8, b as u8]),
                                _ => None,
                            },
                        });
                    }
                }
            }
            "NODE" => {
                let is_playlist = a.get("Type").map(String::as_str) == Some("1");
                let name = a.get("Name").cloned().unwrap_or_default();
                if is_playlist {
                    let path: Vec<&str> =
                        nodes.iter().map(|(n, _)| n.as_str()).filter(|n| *n != "ROOT").chain([name.as_str()]).collect();
                    let p = RbPlaylist { name: path.join(" / "), tracks: vec![] };
                    if empty {
                        lib.playlists.push(p);
                    } else {
                        open_playlist = Some(p);
                    }
                }
                if !empty {
                    nodes.push((name, is_playlist));
                }
            }
            "TRACK" => {
                if let (Some(p), Some(k)) = (open_playlist.as_mut(), a.get("Key")) {
                    p.tracks.push(k.clone());
                }
            }
            _ => {}
        }
    }
    if !complete {
        return Err("not a complete rekordbox XML export (rekordbox: File > Export Collection in xml format)".into());
    }
    Ok(lib)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DJ_PLAYLISTS Version="1.0.0">
  <PRODUCT Name="rekordbox" Version="6.8.5" Company="AlphaTheta"/>
  <COLLECTION Entries="2">
    <TRACK TrackID="11" Name="Song &amp; Co" Artist="DJ" Size="1234" AverageBpm="124.00" Tonality="Am"
      Location="file://localhost/C:/Users/me/Music/House/Song%20One.mp3">
      <TEMPO Inizio="0.025" Bpm="124.00" Metro="4/4" Battito="1"/>
      <POSITION_MARK Name="Drop" Type="0" Start="61.2" Num="0" Red="40" Green="226" Blue="20"/>
      <POSITION_MARK Name="" Type="4" Start="10.0" End="17.7" Num="-1"/>
    </TRACK>
    <TRACK TrackID="12" Name="Plain" Size="99" Location="file://localhost/C:/Users/me/Music/plain.wav"/>
  </COLLECTION>
  <PLAYLISTS>
    <NODE Type="0" Name="ROOT" Count="1">
      <NODE Type="0" Name="Gigs" Count="1">
        <NODE Name="Friday" Type="1" KeyType="0" Entries="2">
          <TRACK Key="12"/>
          <TRACK Key="11"/>
        </NODE>
      </NODE>
    </NODE>
  </PLAYLISTS>
</DJ_PLAYLISTS>"#;

    #[test]
    fn tracks_keep_grid_cues_and_decoded_location() {
        let lib = parse(XML).unwrap();
        assert_eq!(lib.tracks.len(), 2);
        let t = &lib.tracks[0];
        assert_eq!(t.name, "Song & Co");
        assert_eq!(t.location, "C:/Users/me/Music/House/Song One.mp3");
        assert_eq!(t.bpm, Some(124.0));
        assert_eq!(t.key.as_deref(), Some("Am"));
        assert_eq!(t.tempos, vec![Tempo { start_s: 0.025, bpm: 124.0, beat: 1 }]);
        assert_eq!(t.marks.len(), 2);
        assert_eq!(t.marks[1].end_s, Some(17.7));
        assert_eq!((t.marks[0].rgb, t.marks[1].rgb), (Some([40, 226, 20]), None));
        assert!(lib.tracks[1].tempos.is_empty());
    }

    #[test]
    fn playlists_are_named_by_their_folder_path() {
        let lib = parse(XML).unwrap();
        assert_eq!(lib.playlists.len(), 1);
        assert_eq!(lib.playlists[0].name, "Gigs / Friday");
        assert_eq!(lib.playlists[0].tracks, vec!["12", "11"]);
    }

    #[test]
    fn broken_cut_or_unrelated_files_are_refused() {
        assert!(parse(&XML[..XML.len() / 2]).is_err(), "a file cut in half");
        assert!(parse(&XML.replace("</COLLECTION>", "</WRONG>")).unwrap_err().contains("damaged"));
        assert!(parse("<html></html>").unwrap_err().contains("not a complete rekordbox XML"));
        assert!(parse("").is_err());
    }

    #[test]
    fn moved_files_match_by_name_and_size() {
        let lib = parse(XML).unwrap();
        let idx = lib.by_name_and_size();
        assert_eq!(idx.get(&("song one.mp3".to_string(), 1234)), Some(&0));
    }

    #[test]
    fn mac_locations_keep_their_leading_slash() {
        assert_eq!(location_to_path("file://localhost/Users/me/a%26b.mp3"), "/Users/me/a&b.mp3");
    }
}
