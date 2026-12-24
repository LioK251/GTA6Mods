//! A separate stream on the USB pad, gated by VODKA's own WASAPI session.

use windows::Win32::Foundation::{E_INVALIDARG, PROPERTYKEY};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, Interface, Result};

const USB_PATH: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc),
    pid: 2,
};

fn dualsense(path: &str) -> bool {
    let path = path.to_ascii_uppercase();
    let path = path.strip_prefix("{1}.").unwrap_or(&path);
    let Some((hardware, instance)) = path.rsplit_once('\\') else {
        return false;
    };
    !instance.is_empty()
        && matches!(
            hardware,
            r"USB\VID_054C&PID_0CE6&MI_00" | r"USB\VID_054C&PID_0DF2&MI_00"
        )
}

fn controllers() -> Result<impl Iterator<Item = IMMDevice>> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let list = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        Ok((0..list.GetCount()?).filter_map(move |i| {
            let device = list.Item(i).ok()?;
            let store = device.OpenPropertyStore(STGM_READ).ok()?;
            let id = store.GetValue(&USB_PATH).ok()?;
            dualsense(&id.to_string()).then_some(device)
        }))
    }
}

pub fn open() -> Option<Usb> {
    let mode = std::env::var("LARP_DS_HAPTICS").unwrap_or_default();
    if matches!(
        mode.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "no"
    ) {
        return None;
    }
    Usb::start(single_controller(controllers().ok()?)?).ok()
}

// With two USB pads the first render endpoint may belong to the other player.
fn single_controller<T>(mut devices: impl Iterator<Item = T>) -> Option<T> {
    let device = devices.next()?;
    devices.next().is_none().then_some(device)
}

// The caller supplies the entire mix format allocation returned by WASAPI.
unsafe fn compatible(format: *const WAVEFORMATEX) -> bool {
    let Some(f) = (unsafe { format.as_ref() }) else {
        return false;
    };
    if f.nChannels != 4
        || f.nSamplesPerSec != 48_000
        || f.wBitsPerSample != 32
        || f.nBlockAlign != 16
        || f.nAvgBytesPerSec != 48_000 * 16
    {
        return false;
    }
    match u32::from(f.wFormatTag) {
        WAVE_FORMAT_IEEE_FLOAT => true,
        WAVE_FORMAT_EXTENSIBLE if f.cbSize >= 22 => {
            let subtype = unsafe { (*format.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat };
            subtype == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        }
        _ => false,
    }
}

fn check_session(control: &IAudioSessionControl2, volume: &ISimpleAudioVolume) -> Result<()> {
    unsafe {
        if control.GetState()? == AudioSessionStateActive
            && control.GetProcessId()? == std::process::id()
            && !volume.GetMute()?.as_bool()
            && volume.GetMasterVolume()? > 0.0
        {
            return Ok(());
        }
    }
    Err(AUDCLNT_E_RESOURCES_INVALIDATED.into())
}

pub struct Usb {
    control: IAudioSessionControl2,
    volume: ISimpleAudioVolume,
    render: IAudioRenderClient,
    client: IAudioClient,
    capacity: u32,
}

impl Usb {
    fn start(device: IMMDevice) -> Result<Self> {
        unsafe {
            let manager: IAudioSessionManager = device.Activate(CLSCTX_ALL, None)?;
            let control = manager.GetAudioSessionControl(None, 0)?.cast()?;
            let volume = manager.GetSimpleAudioVolume(None, 0)?;
            check_session(&control, &volume)?;

            // A unique GUID prevents our stream from keeping the game's session active.
            let session = GUID::new()?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let init = if compatible(format) {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_NOPERSIST,
                    500_000,
                    0,
                    format,
                    Some(&session),
                )
            } else {
                Err(AUDCLNT_E_UNSUPPORTED_FORMAT.into())
            };
            CoTaskMemFree(Some(format.cast()));
            init?;
            let capacity = client.GetBufferSize()?;
            let render = client.GetService()?;
            client.Start()?;
            Ok(Self {
                control,
                volume,
                render,
                client,
                capacity,
            })
        }
    }

    pub fn write(&self, frames: &[[f32; 2]]) -> Result<()> {
        check_session(&self.control, &self.volume)?;
        if frames.len() > 480 {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            let room = self
                .capacity
                .saturating_sub(self.client.GetCurrentPadding()?);
            let count = frames.len().min(room as usize);
            if count == 0 {
                return Ok(());
            }
            let out = self.render.GetBuffer(count as u32)?.cast::<[f32; 4]>();
            for (i, &frame) in frames[frames.len() - count..].iter().enumerate() {
                out.add(i).write(actuators(frame));
            }
            self.render.ReleaseBuffer(count as u32, 0)
        }
    }
}

fn actuators([left, right]: [f32; 2]) -> [f32; 4] {
    if left.abs() <= 0.5 && right.abs() <= 0.5 {
        [0.0, 0.0, left, right]
    } else {
        [0.0; 4]
    }
}

impl Drop for Usb {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            let _ = self.client.Reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambiguous_pads_use_game_feedback() {
        assert_eq!(single_controller(std::iter::empty::<u8>()), None);
        assert_eq!(single_controller([1].into_iter()), Some(1));
        assert_eq!(single_controller([1, 2].into_iter()), None);
    }

    #[test]
    fn only_sony_usb_audio_interfaces() {
        assert!(dualsense(r"{1}.USB\VID_054C&PID_0CE6&MI_00\test"));
        assert!(dualsense(r"usb\vid_054c&pid_0df2&mi_00\test"));
        for path in [
            "DualSense Wireless Controller",
            r"{1}.BTHENUM\VID_054C&PID_0CE6&MI_00\test",
            r"{1}.USB\VID_054C&PID_0CE60&MI_00\test",
            r"{1}.USB\VID_1234&PID_0CE6&MI_00\test",
        ] {
            assert!(!dualsense(path));
        }
    }

    #[test]
    fn requires_quad_float_and_keeps_front_channels_silent() {
        let mut mix = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                nChannels: 4,
                nSamplesPerSec: 48_000,
                nAvgBytesPerSec: 48_000 * 16,
                nBlockAlign: 16,
                wBitsPerSample: 32,
                cbSize: 22,
            },
            SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
            ..Default::default()
        };
        assert!(unsafe { compatible((&raw const mix).cast()) });
        mix.SubFormat = GUID::zeroed();
        assert!(!unsafe { compatible((&raw const mix).cast()) });
        mix.Format.wFormatTag = WAVE_FORMAT_IEEE_FLOAT as u16;
        mix.Format.nChannels = 2;
        assert!(!unsafe { compatible(&mix.Format) });
        assert_eq!(actuators([0.2, -0.3]), [0.0, 0.0, 0.2, -0.3]);
        assert_eq!(actuators([0.0, f32::NAN]), [0.0; 4]);
    }

    #[test]
    #[ignore = "requires a connected USB DualSense, reads endpoint properties only"]
    fn probe_usb_properties() -> Result<()> {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let count = controllers().map(|devices| {
            devices
                .filter(|device| unsafe {
                    let Ok(client) = device.Activate::<IAudioClient>(CLSCTX_ALL, None) else {
                        return false;
                    };
                    let Ok(format) = client.GetMixFormat() else {
                        return false;
                    };
                    let ok = compatible(format);
                    CoTaskMemFree(Some(format.cast()));
                    ok
                })
                .count()
        });
        unsafe { CoUninitialize() };
        let count = count?;
        println!("Compatible USB DualSense endpoints (quad float, 48 kHz) = {count}");
        assert!(count > 0);
        Ok(())
    }
}
