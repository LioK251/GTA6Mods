//! Keep the original COM interface per session, even across endpoint changes.
use crate::bridge::DESKTOP;
use std::collections::HashMap;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows_core::{Interface, Result};

struct Saved {
    control: ISimpleAudioVolume,
    volume: f32,
}
impl Drop for Saved {
    fn drop(&mut self) {
        unsafe {
            // A later change in the Windows mixer belongs to the user.
            if self.control.GetMasterVolume().is_ok_and(|v| v == DESKTOP) {
                let _ = self.control.SetMasterVolume(self.volume, std::ptr::null());
            }
        }
    }
}

#[derive(Default)]
pub struct Sessions {
    saved: HashMap<Vec<u16>, Saved>,
    pub source: u32,
}
impl Sessions {
    // Process loopback is post-session gain. Mute would silence the capture too.
    pub fn suppress(&mut self, pids: &[u32]) -> Result<bool> {
        let mut changed = false;
        let mut active = Vec::new();
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devices = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for d in 0..devices.GetCount()? {
                let Ok(dev) = devices.Item(d) else { continue };
                let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                    continue;
                };
                let Ok(list) = mgr.GetSessionEnumerator() else {
                    continue;
                };
                for i in 0..list.GetCount().unwrap_or(0) {
                    let Ok(ctrl) = list
                        .GetSession(i)
                        .and_then(|c| c.cast::<IAudioSessionControl2>())
                    else {
                        continue;
                    };
                    let pid = ctrl.GetProcessId().unwrap_or(0);
                    if pid == 0 || !pids.contains(&pid) {
                        continue;
                    }
                    let control: ISimpleAudioVolume = ctrl.cast()?;
                    let volume = control.GetMasterVolume()?;
                    if volume == 0. || control.GetMute()?.as_bool() {
                        continue;
                    }
                    if volume != DESKTOP {
                        let ptr = ctrl.GetSessionInstanceIdentifier()?;
                        let key = ptr.as_wide().to_vec();
                        CoTaskMemFree(Some(ptr.0.cast()));
                        control.SetMasterVolume(DESKTOP, std::ptr::null())?;
                        self.saved
                            .entry(key)
                            .and_modify(|saved| saved.volume = volume)
                            .or_insert_with(|| Saved { control, volume });
                        changed = true;
                    }
                    // WebView2 can render in a child excluded from its launcher's loopback.
                    if ctrl.GetState()? == AudioSessionStateActive {
                        active.push((pid, ctrl));
                    }
                }
            }
        }
        self.source = match active.as_slice() {
            [] => 0,
            [(pid, _)] => *pid,
            _ => choose(
                self.source,
                active.iter().map(|(pid, ctrl)| {
                    let peak = ctrl
                        .cast::<Endpoints::IAudioMeterInformation>()
                        .and_then(|meter| unsafe { meter.GetPeakValue() })
                        .unwrap_or(0.);
                    (*pid, peak)
                }),
            ),
        };
        Ok(changed)
    }
    pub fn managed(&self) -> bool {
        self.source != 0
    }
}

// Prefer a sounding WebView, keeping the current loopback through quiet passages.
fn choose(current: u32, sessions: impl Iterator<Item = (u32, f32)>) -> u32 {
    let mut best = (0, -1.);
    for (pid, peak) in sessions {
        let score = peak.max(0.) * if pid == current { 1.5 } else { 1. };
        if score > best.1 || (score == best.1 && pid == current) {
            best = (pid, score);
        }
    }
    best.0
}

#[test]
fn selects_sounding_webview_without_flapping() {
    assert_eq!(choose(1, [(1, 0.), (2, 0.000001), (3, 0.)].into_iter()), 2);
    assert_eq!(choose(2, [(1, 0.12), (2, 0.1)].into_iter()), 2);
    assert_eq!(choose(2, [(1, 0.), (2, 0.)].into_iter()), 2);
    assert_eq!(choose(2, [(3, 0.)].into_iter()), 3);
}
