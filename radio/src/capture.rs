use std::sync::mpsc;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{BLOB, StructuredStorage::PROPVARIANT};
use windows::Win32::System::Variant::VT_BLOB;
use windows_core::{HRESULT, Interface, Ref, Result, implement};

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Ready(mpsc::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Ready_Impl {
    fn ActivateCompleted(&self, _: Ref<'_, IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: 3,
    nChannels: 2,
    nSamplesPerSec: 48_000,
    nAvgBytesPerSec: 384_000,
    nBlockAlign: 8,
    wBitsPerSample: 32,
    cbSize: 0,
};

pub struct Capture {
    client: IAudioClient,
    reader: IAudioCaptureClient,
}

impl Capture {
    pub fn open(pid: u32) -> Result<Self> {
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        let (tx, rx) = mpsc::channel();
        let handler: IActivateAudioInterfaceCompletionHandler = Ready(tx).into();
        unsafe {
            // VT_BLOB borrows stack memory. PropVariantClear must not free it.
            let mut prop = std::mem::ManuallyDrop::new(PROPVARIANT::default());
            let inner = &mut *prop.Anonymous.Anonymous;
            inner.vt = VT_BLOB;
            inner.Anonymous.blob = BLOB {
                cbSize: size_of_val(&params) as u32,
                pBlobData: (&raw mut params).cast(),
            };
            let op = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*prop),
                &handler,
            )?;
            rx.recv_timeout(std::time::Duration::from_secs(3))
                .map_err(|_| E_FAIL)?;
            let mut status = HRESULT::default();
            let mut object = None;
            op.GetActivateResult(&mut status, &mut object)?;
            status.ok()?;
            let client: IAudioClient = object.ok_or(E_FAIL)?.cast()?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
                0,
                0,
                &FORMAT,
                None,
            )?;
            let reader = client.GetService()?;
            client.Start()?;
            Ok(Self { client, reader })
        }
    }

    pub fn drain(&self, mut consume: impl FnMut(&[f32])) -> Result<()> {
        unsafe {
            for _ in 0..32 {
                if self.reader.GetNextPacketSize()? == 0 {
                    break;
                }
                let mut data = std::ptr::null_mut();
                let (mut frames, mut flags) = (0, 0);
                self.reader
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if frames == 0 {
                    break;
                }
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 && !data.is_null() {
                    consume(std::slice::from_raw_parts(data.cast(), frames as usize * 2));
                } else {
                    let mut left = frames as usize * 2;
                    while left > 0 {
                        let n = left.min(2048);
                        consume(&[0.; 2048][..n]);
                        left -= n;
                    }
                }
                self.reader.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::*;
    #[test]
    #[ignore = "requires a Windows render endpoint"]
    fn isolated_loopback() -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            let id = windows_core::GUID::new()?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_NOPERSIST,
                1_000_000,
                0,
                &FORMAT,
                Some(&id),
            )?;
            let vol: ISimpleAudioVolume = client.GetService()?;
            let mut managed = crate::session::Sessions::default();
            vol.SetMute(false, std::ptr::null())?;
            vol.SetMasterVolume(0.021, std::ptr::null())?;
            let pids = [u32::MAX, std::process::id()];
            let mut switched = crate::session::Sessions::default();
            assert!(switched.suppress(&pids)?);
            vol.SetMasterVolume(0., std::ptr::null())?;
            assert!(!switched.suppress(&pids)?);
            assert!(!switched.managed());
            drop(switched);
            assert_eq!(vol.GetMasterVolume()?, 0.);
            vol.SetMasterVolume(0.012, std::ptr::null())?;
            assert!(managed.suppress(&pids)?);
            vol.SetMasterVolume(0.021, std::ptr::null())?;
            assert!(managed.suppress(&pids)?);
            assert!(!managed.suppress(&pids)?);
            assert_eq!(vol.GetMasterVolume()?, crate::bridge::DESKTOP);
            assert!(!managed.managed(), "inactive renderer must not win");
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;
            assert!(!managed.suppress(&pids)?);
            let mut reconnected = crate::session::Sessions::default();
            assert!(!reconnected.suppress(&pids)?);
            assert!(
                reconnected.managed(),
                "a session already at -100 dB must enable capture"
            );
            drop(reconnected);
            assert_eq!(vol.GetMasterVolume()?, crate::bridge::DESKTOP);
            assert_eq!(managed.source, std::process::id());
            let capture = Capture::open(managed.source)?;
            let map = crate::bridge::Mapping::open(
                &format!("Test-{:?}", windows_core::GUID::new()?),
                true,
            )?;
            map.enabled.store(9, std::sync::atomic::Ordering::Release);
            for mute in [true, false] {
                vol.SetMute(mute, std::ptr::null())?;
                let mut peak = 0f32;
                for n in 0..50 {
                    let count = client.GetBufferSize()? - client.GetCurrentPadding()?;
                    if count != 0 {
                        let buf = std::slice::from_raw_parts_mut(
                            render.GetBuffer(count)?.cast::<f32>(),
                            count as usize * 2,
                        );
                        for (i, pair) in buf.chunks_exact_mut(2).enumerate() {
                            pair.fill((std::f32::consts::TAU * i as f32 / 48.).sin() * 0.25);
                        }
                        render.ReleaseBuffer(count, 0)?;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(6));
                    capture.drain(|s| {
                        if n > 24 {
                            crate::worker::forward(&map, 9, s);
                            for v in s {
                                peak = peak.max(v.abs())
                            }
                        }
                    })?;
                }
                println!("muted={mute}, peak={peak}");
                if !mute {
                    assert!((peak / crate::bridge::DESKTOP - 0.25).abs() < 0.02);
                    let mut pcm = [0; 960];
                    map.read(9, &mut 0, &mut pcm);
                    assert!((7500..8600).contains(pcm.iter().max().unwrap()));
                }
            }
            client.Stop()?;
            managed.set_gain(&pids, 0.1)?;
            assert!((vol.GetMasterVolume()? - 0.0021).abs() < 1e-6);
            managed.set_gain(&pids, 0.2)?;
            assert!((vol.GetMasterVolume()? - 0.0042).abs() < 1e-6);
            managed.suppress(&pids)?;
            assert_eq!(vol.GetMasterVolume()?, crate::bridge::DESKTOP);
            drop(managed);
            assert!((vol.GetMasterVolume()? - 0.021).abs() < 1e-6);
            assert!(!vol.GetMute()?.as_bool());
        }
        Ok(())
    }
}
