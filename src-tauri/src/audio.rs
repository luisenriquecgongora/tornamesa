//! Which audio files a Pioneer player can play. Limits follow the XDJ-XZ manual and spec page:
//! MP3, AAC, and WAV/AIFF/FLAC at 16 or 24 bit and 44.1 or 48 kHz; no ALAC (see docs/RESEARCH.md).
//! Only file headers are read; music files are never changed.

use serde::Serialize;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const AUDIO_EXTENSIONS: [&str; 7] = ["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac"];

pub fn is_audio(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    AUDIO_EXTENSIONS.contains(&ext.as_str())
}

/// Sample layout read from a PCM header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pcm {
    pub bits: u16,
    pub rate: u32,
    /// IEEE float samples (WAV format 3, or extensible with a float sub-format).
    pub float: bool,
    /// WAVE_FORMAT_EXTENSIBLE: some CDJs reject it even when the samples are fine.
    pub extensible: bool,
}

/// Why a player cannot play a file, or `None` when it can.
pub fn pcm_problem(p: &Pcm) -> Option<String> {
    if p.float {
        return Some(format!("{}-bit float samples; players need 16 or 24-bit PCM", p.bits));
    }
    if p.bits != 16 && p.bits != 24 {
        return Some(format!("{}-bit; players need 16 or 24-bit", p.bits));
    }
    if p.rate != 44_100 && p.rate != 48_000 {
        return Some(format!("{:.1} kHz; the XDJ-XZ needs 44.1 or 48 kHz", p.rate as f64 / 1000.0));
    }
    None
}

/// The `fmt ` chunk of a RIFF/WAVE file.
pub fn parse_wav_fmt(buf: &[u8]) -> Option<Pcm> {
    if buf.len() < 12 || &buf[0..4] != b"RIFF" || &buf[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12;
    while i + 8 <= buf.len() {
        let id = &buf[i..i + 4];
        let len = u32::from_le_bytes([buf[i + 4], buf[i + 5], buf[i + 6], buf[i + 7]]) as usize;
        if id == b"fmt " {
            let f = buf.get(i + 8..i + 8 + len.min(40))?;
            if f.len() < 16 {
                return None;
            }
            let tag = u16::from_le_bytes([f[0], f[1]]);
            let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            let bits = u16::from_le_bytes([f[14], f[15]]);
            let extensible = tag == 0xFFFE;
            // Extensible: the sub-format GUID starts at byte 24 with the real format tag.
            let real = if extensible && f.len() >= 26 { u16::from_le_bytes([f[24], f[25]]) } else { tag };
            return Some(Pcm { bits, rate, float: real == 3, extensible });
        }
        i += 8 + len + (len & 1);
    }
    None
}

/// 80-bit IEEE extended float, as AIFF stores its sample rate.
fn extended_to_f64(b: &[u8]) -> f64 {
    let exp = (((b[0] as i32) & 0x7f) << 8 | b[1] as i32) - 16383;
    let mant = u64::from_be_bytes([b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9]]);
    mant as f64 * 2f64.powi(exp - 63)
}

/// The `COMM` chunk of an AIFF / AIFF-C file.
pub fn parse_aiff_comm(buf: &[u8]) -> Option<Pcm> {
    if buf.len() < 12 || &buf[0..4] != b"FORM" || !(&buf[8..12] == b"AIFF" || &buf[8..12] == b"AIFC") {
        return None;
    }
    let mut i = 12;
    while i + 8 <= buf.len() {
        let id = &buf[i..i + 4];
        let len = u32::from_be_bytes([buf[i + 4], buf[i + 5], buf[i + 6], buf[i + 7]]) as usize;
        if id == b"COMM" {
            let c = buf.get(i + 8..i + 8 + len.min(22))?;
            if c.len() < 18 {
                return None;
            }
            let bits = u16::from_be_bytes([c[6], c[7]]);
            let rate = extended_to_f64(&c[8..18]).round() as u32;
            let float = c.len() >= 22 && (&c[18..22] == b"fl32" || &c[18..22] == b"fl64" || &c[18..22] == b"FL32");
            return Some(Pcm { bits, rate, float, extensible: false });
        }
        i += 8 + len + (len & 1);
    }
    None
}

/// The FLAC STREAMINFO block.
pub fn parse_flac(buf: &[u8]) -> Option<Pcm> {
    if buf.len() < 26 || &buf[0..4] != b"fLaC" {
        return None;
    }
    let s = &buf[8..];
    let rate = ((s[10] as u32) << 12) | ((s[11] as u32) << 4) | ((s[12] as u32) >> 4);
    let bits = ((((s[12] & 1) as u16) << 4) | ((s[13] >> 4) as u16)) + 1;
    Some(Pcm { bits, rate, float: false, extensible: false })
}

/// Apple Lossless inside an MP4 container (its sample description says "alac").
pub fn mp4_is_alac(buf: &[u8]) -> bool {
    buf.windows(8).any(|w| &w[0..4] == b"stsd") && buf.windows(4).any(|w| w == b"alac")
}

fn read_head(path: &Path, max: usize) -> std::io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    let mut buf = Vec::new();
    f.by_ref().take(max as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// WAV headers usually sit at the start, but some editors put large chunks first. Read chunk
/// headers by seeking, so a 100 MB file costs a few small reads.
fn read_wav_fmt(path: &Path) -> std::io::Result<Option<Pcm>> {
    let mut f = File::open(path)?;
    let mut head = [0u8; 12];
    if f.read_exact(&mut head).is_err() {
        return Ok(None);
    }
    let mut pos = 12u64;
    let size = f.metadata()?.len();
    while pos + 8 <= size {
        f.seek(SeekFrom::Start(pos))?;
        let mut h = [0u8; 8];
        f.read_exact(&mut h)?;
        let len = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
        if &h[0..4] == b"fmt " {
            let mut body = vec![0u8; len.min(40) as usize];
            f.read_exact(&mut body)?;
            let mut buf = head.to_vec();
            buf.extend_from_slice(&h);
            buf.extend_from_slice(&body);
            return Ok(parse_wav_fmt(&buf));
        }
        pos += 8 + len + (len & 1);
    }
    Ok(None)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Playability {
    pub playable: bool,
    /// Why not, or a caution for files that should play.
    pub note: Option<String>,
}

pub fn check(path: &Path) -> Playability {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let ok = Playability { playable: true, note: None };
    let no = |n: String| Playability { playable: false, note: Some(n) };
    let pcm = match ext.as_str() {
        "mp3" | "aac" => return ok,
        "m4a" => {
            return match read_head(path, 8 * 1024 * 1024) {
                Ok(b) if mp4_is_alac(&b) => no("Apple Lossless (ALAC); the XDJ-XZ does not play it".into()),
                _ => ok,
            }
        }
        "wav" => read_wav_fmt(path).ok().flatten(),
        "aif" | "aiff" => read_head(path, 64 * 1024).ok().and_then(|b| parse_aiff_comm(&b)),
        "flac" => read_head(path, 64).ok().and_then(|b| parse_flac(&b)),
        _ => return no("not an audio format players read".into()),
    };
    match pcm {
        None => no("could not read the audio header".into()),
        Some(p) => match pcm_problem(&p) {
            Some(why) => no(why),
            None if p.extensible => Playability {
                playable: true,
                note: Some("WAV extensible header: some CDJs reject it".into()),
            },
            None => ok,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(tag: u16, bits: u16, rate: u32, sub: Option<u16>) -> Vec<u8> {
        let mut fmt = Vec::new();
        fmt.extend(tag.to_le_bytes());
        fmt.extend(2u16.to_le_bytes());
        fmt.extend(rate.to_le_bytes());
        fmt.extend((rate * 2 * bits as u32 / 8).to_le_bytes());
        fmt.extend((2 * bits / 8).to_le_bytes());
        fmt.extend(bits.to_le_bytes());
        if let Some(s) = sub {
            fmt.extend(22u16.to_le_bytes());
            fmt.extend(bits.to_le_bytes());
            fmt.extend(3u32.to_le_bytes());
            fmt.extend(s.to_le_bytes());
            fmt.extend([0u8; 14]);
        }
        let mut b = b"RIFF\0\0\0\0WAVE".to_vec();
        b.extend(b"LIST");
        b.extend(4u32.to_le_bytes());
        b.extend(b"INFO");
        b.extend(b"fmt ");
        b.extend((fmt.len() as u32).to_le_bytes());
        b.extend(fmt);
        b
    }

    #[test]
    fn plain_16_and_24_bit_wavs_play() {
        assert_eq!(pcm_problem(&parse_wav_fmt(&wav(1, 16, 44_100, None)).unwrap()), None);
        assert_eq!(pcm_problem(&parse_wav_fmt(&wav(1, 24, 48_000, None)).unwrap()), None);
    }

    #[test]
    fn float_32_bit_and_high_rate_wavs_do_not() {
        assert!(pcm_problem(&parse_wav_fmt(&wav(3, 32, 44_100, None)).unwrap()).unwrap().contains("float"));
        assert!(pcm_problem(&parse_wav_fmt(&wav(1, 24, 96_000, None)).unwrap()).unwrap().contains("96.0 kHz"));
        let ext_float = parse_wav_fmt(&wav(0xFFFE, 32, 48_000, Some(3))).unwrap();
        assert!(ext_float.float && ext_float.extensible);
        let ext_pcm = parse_wav_fmt(&wav(0xFFFE, 24, 48_000, Some(1))).unwrap();
        assert!(!ext_pcm.float && ext_pcm.extensible && pcm_problem(&ext_pcm).is_none());
    }

    #[test]
    fn aiff_rate_comes_from_its_extended_float() {
        let mut comm = Vec::new();
        comm.extend(2u16.to_be_bytes());
        comm.extend(1000u32.to_be_bytes());
        comm.extend(16u16.to_be_bytes());
        // 44100 as 80-bit extended: exponent 0x400E, mantissa 0xAC44 << 48.
        comm.extend([0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]);
        let mut b = b"FORM\0\0\0\0AIFF".to_vec();
        b.extend(b"COMM");
        b.extend((comm.len() as u32).to_be_bytes());
        b.extend(comm);
        assert_eq!(parse_aiff_comm(&b), Some(Pcm { bits: 16, rate: 44_100, float: false, extensible: false }));
    }

    #[test]
    fn flac_streaminfo_gives_rate_and_bits() {
        let mut b = b"fLaC".to_vec();
        b.extend([0x80, 0, 0, 34]);
        let mut si = vec![0u8; 34];
        // 48000 Hz = 0xBB80 -> 20 bits; 2 channels; 24 bits -> 23 stored.
        let rate: u32 = 48_000;
        si[10] = (rate >> 12) as u8;
        si[11] = (rate >> 4) as u8;
        si[12] = ((rate & 0xF) << 4) as u8 | (1 << 1) | ((23 >> 4) & 1);
        si[13] = ((23 & 0xF) << 4) as u8;
        b.extend(si);
        assert_eq!(parse_flac(&b), Some(Pcm { bits: 24, rate: 48_000, float: false, extensible: false }));
    }

    #[test]
    fn alac_in_m4a_is_spotted() {
        assert!(mp4_is_alac(b"....stsd....alac...."));
        assert!(!mp4_is_alac(b"....stsd....mp4a...."));
    }
}
