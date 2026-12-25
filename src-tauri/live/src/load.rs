//! Reads a music file into memory. The file is never changed.
use crate::track::Frame;
use std::path::Path;
use symphonia::core::{audio::SampleBuffer, codecs::CODEC_TYPE_NULL, errors::Error, formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint};

/// Longer files are refused: 90 minutes already take about 1 GB of memory.
const MAX_MINUTES: usize = 90;

/// The whole song as 16-bit stereo, and its sample rate. The first frame is the same one
/// Tornamesa's analysis starts at, so grids and cues fit without an offset.
pub fn decode(path: &Path) -> Result<(u32, Vec<Frame>), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("cannot open audio: {e}"))?
        .format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or("no audio track")?;
    let (id, rate) = (track.id, track.codec_params.sample_rate.ok_or("unknown sample rate")?);
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &Default::default()).map_err(|e| format!("unsupported codec: {e}"))?;
    let mut out: Vec<Frame> = Vec::with_capacity(track.codec_params.n_frames.unwrap_or(0).min(rate as u64 * 1200) as usize);
    let mut buf: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(format!("read error: {e}")),
        };
        if packet.track_id() != id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(a) => a,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("decode error: {e}")),
        };
        let (spec, frames) = (*audio.spec(), audio.capacity());
        let channels = spec.channels.count().max(1);
        if buf.as_ref().is_none_or(|b| b.capacity() < frames * channels) {
            buf = Some(SampleBuffer::new(frames as u64, spec));
        }
        let b = buf.as_mut().expect("made above");
        b.copy_interleaved_ref(audio);
        let to = |x: f32| (x * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
        out.extend(b.samples().chunks_exact(channels).map(|c| [to(c[0]), to(c[channels.min(2) - 1])]));
        if out.len() > rate as usize * 60 * MAX_MINUTES {
            return Err(format!("longer than {MAX_MINUTES} minutes"));
        }
    }
    if out.is_empty() {
        return Err("no sound in this file".into());
    }
    Ok((rate, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_file_loads_exactly() {
        let data: Vec<u8> = [[1i16, -1], [300, -300], [32_767, -32_768]].iter().flatten().flat_map(|s| s.to_le_bytes()).collect();
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(192_000u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(&data);
        let path = std::env::temp_dir().join(format!("tornamesa-live-{}.wav", std::process::id()));
        std::fs::write(&path, wav).unwrap();
        let got = decode(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(got.unwrap(), (48_000, vec![[1, -1], [300, -300], [32_767, -32_768]]));
    }
}
