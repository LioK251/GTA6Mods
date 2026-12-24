//! Shared local playlist clock, file decoder and Windows audio output.
use crate::multiplayer::utc_ms;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
pub static STOP: AtomicBool = AtomicBool::new(false);
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator,
    MMDeviceEnumerator, WAVEFORMATEX, eConsole, eRender,
};
const PLAYBACK_RATE: u32 = 48_000;
const CHANNELS: u16 = 2;

pub type AudioResult<T> = Result<T, Box<dyn std::error::Error>>;
// All clients loop the same ordered playlist from the Unix epoch, even on a late join.
pub fn scheduled(lengths: &[u64], now: u64) -> Option<(usize, u64)> {
    let total = lengths
        .iter()
        .try_fold(0u64, |sum, &len| sum.checked_add(len))?;
    let mut offset = now.checked_rem(total)?;
    for (idx, &len) in lengths.iter().enumerate() {
        if offset < len {
            return Some((idx, now - offset));
        }
        offset -= len;
    }
    None
}

pub fn duration_ms(path: &Path) -> AudioResult<u64> {
    let mut audio = Audio::open(path)?;
    let params = &audio
        .format
        .tracks()
        .iter()
        .find(|t| t.id == audio.track)
        .ok_or("missing track")?
        .codec_params;
    let mut frames = params.n_frames.unwrap_or_default();
    // MP3 length can be a bitrate estimate. Count compressed packets without decoding.
    if frames == 0 || params.codec == symphonia::core::codecs::CODEC_TYPE_MP3 {
        frames = 0;
        while !STOP.load(Ordering::Acquire) {
            let Ok(packet) = audio.format.next_packet() else {
                break;
            };
            if packet.track_id() == audio.track {
                frames = frames.saturating_add(packet.dur());
            }
        }
    }
    Ok(frames.saturating_mul(1000) / u64::from(audio.rate))
}

pub fn scan_tracks(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file()
            && let Some(ext) = p.extension().and_then(|e| e.to_str())
        {
            let lower = ext.to_ascii_lowercase();
            if matches!(lower.as_str(), "mp3" | "wav" | "ogg" | "flac") {
                files.push(p);
            }
        }
    }
    files.sort();
    files
}

pub struct Audio {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track: u32,
    pub rate: u32,
    stereo: Vec<f32>,
}

impl Audio {
    pub fn open(path: &Path) -> AudioResult<Self> {
        let mss = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )?
            .format;
        let t = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or("missing track")?;
        let rate = t.codec_params.sample_rate.unwrap_or(PLAYBACK_RATE);
        if !(8000..=384000).contains(&rate) {
            return Err("unsupported sample rate".into());
        }
        let decoder =
            symphonia::default::get_codecs().make(&t.codec_params, &DecoderOptions::default())?;
        Ok(Self {
            track: t.id,
            rate,
            format,
            decoder,
            stereo: Vec::new(),
        })
    }

    pub fn join(&mut self, path: &Path, start: u64) -> AudioResult<u64> {
        use symphonia::core::formats::{SeekMode, SeekTo};
        // Leave decoder preroll for MP3 and trim the remainder against the clock.
        let ts = utc_ms().saturating_sub(start).saturating_sub(400) * u64::from(self.rate) / 1000;
        if ts == 0 {
            return Ok(0);
        }
        if let Ok(result) = self.format.seek(
            SeekMode::Accurate,
            SeekTo::TimeStamp {
                ts,
                track_id: self.track,
            },
        ) && result.actual_ts <= ts
        {
            self.decoder.reset();
            return Ok(result.actual_ts);
        }
        *self = Self::open(path)?;
        Ok(0)
    }

    pub fn next_pcm(&mut self) -> AudioResult<Option<&[f32]>> {
        while !STOP.load(Ordering::Acquire) {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break;
                }
                Err(e) => return Err(e.into()),
            };
            if packet.track_id() != self.track {
                continue;
            }
            let Ok(decoded) = self.decoder.decode(&packet) else {
                continue;
            };
            let spec = *decoded.spec();
            let channels = spec.channels.count();
            if channels == 0 || spec.rate != self.rate {
                return Err("invalid format".into());
            }
            let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            buf.copy_interleaved_ref(decoded);
            self.stereo.clear();
            for frame in buf.samples().chunks_exact(channels) {
                self.stereo.push(frame[0]);
                self.stereo.push(frame[1.min(channels - 1)]);
            }
            return Ok(Some(&self.stereo));
        }
        Ok(None)
    }
}

pub fn open_wasapi_render(
    sample_rate: u32,
) -> Result<(IAudioClient, IAudioRenderClient, u32), Box<dyn std::error::Error>> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let wfx = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: CHANNELS,
            nSamplesPerSec: sample_rate,
            nAvgBytesPerSec: sample_rate * u32::from(CHANNELS) * 2,
            nBlockAlign: CHANNELS * 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            500_000,
            0,
            &wfx,
            None,
        )?;
        let buf_frames = client.GetBufferSize()?;
        let render: IAudioRenderClient = client.GetService()?;
        Ok((client, render, buf_frames))
    }
}
