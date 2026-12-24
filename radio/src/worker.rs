use crate::{
    bridge::{self, DESKTOP, STOP, Shared},
    capture::Capture,
    i18n, launcher,
    session::Sessions,
    smtc::{SmtcController, Status, TrackInfo},
};
use gta6_common::ini::Ini;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::*};
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

fn sleep(ms: u64) {
    thread::sleep(Duration::from_millis(ms))
}

#[derive(Default)]
struct Playback {
    manual_pause: bool,
    was_playing: bool,
    attempts_left: u8,
    requested: Option<Instant>,
}
impl Playback {
    fn select(&mut self, switched: bool) {
        if switched {
            self.manual_pause = false;
        }
        self.was_playing = false;
        self.attempts_left = 3;
        self.requested = None;
    }

    fn should_start(&mut self, info: &TrackInfo, signal: bool) -> bool {
        // SMTC can report a stale Playing state while a previous Pause is still settling.
        if signal {
            self.was_playing = true;
            self.attempts_left = 0;
        }
        match info.status {
            Some(Status::Playing) => {
                self.manual_pause = false;
            }
            Some(Status::Paused) if self.was_playing => self.manual_pause = true,
            Some(Status::Paused | Status::Stopped | Status::Opened)
                if info.can_play
                    && !self.manual_pause
                    && self.attempts_left > 0
                    && self
                        .requested
                        .is_none_or(|at| at.elapsed() >= Duration::from_millis(1500)) =>
            {
                self.attempts_left -= 1;
                return true;
            }
            _ => {}
        }
        false
    }
}

pub fn run(map: &Shared, ini: &Ini) {
    let mut smtc = SmtcController::new();
    let mut sync = crate::sync::RadioSync::open(ini, map);
    let mut last_launch = [None; 2];
    let mut last_selection = 0;
    let mut playback = [Playback::default(), Playback::default()];
    let mut held = [Sessions::default(), Sessions::default()];
    let mut restore_at = [None, None];
    let mut warned = false;
    loop {
        let cmd = map.request.load(Acquire);
        if cmd == STOP {
            break;
        }
        let Some(svc) = bridge::service(cmd) else {
            if let Some(client) = sync.as_mut() {
                client.nearby(map, cmd, &mut smtc, &mut held, &mut restore_at);
            }
            for (session, deadline) in held.iter_mut().zip(&mut restore_at) {
                restore_if_due(session, deadline);
            }
            sleep(40);
            continue;
        };
        if svc == i18n::Service::Local {
            last_selection = cmd;
            crate::local::play(map, cmd, sync.as_mut().map(|s| &mut s.peers), false, || {
                for (session, deadline) in held.iter_mut().zip(&mut restore_at) {
                    restore_if_due(session, deadline);
                }
            });
            continue;
        }
        let current = || map.request.load(Acquire) == cmd;
        let ru = cmd & 4 != 0;
        let slot = svc as usize;
        let pids = launcher::find_service_process_tree(svc);
        if !current() {
            continue;
        }
        let selected = last_selection != cmd;
        let player = &mut playback[slot];
        if selected {
            // Switching back from another station is an explicit new Play request.
            player.select(bridge::service(last_selection) != Some(svc));
            last_selection = cmd;
            warned = false;
        }
        let Some(&root) = pids.first() else {
            if selected
                && last_launch[slot].is_none_or(|t: Instant| t.elapsed() >= Duration::from_secs(15))
            {
                last_launch[slot] = Some(Instant::now());
                let msg = if launcher::launch_background(svc, ini) {
                    i18n::msg_launching(svc, ru)
                } else {
                    i18n::msg_launch_failed(svc, ru)
                };
                map.send(cmd, &msg);
            }
            sleep(300);
            continue;
        };
        let stop = AtomicBool::new(false);
        let source = AtomicU32::new(0);
        let signal = AtomicBool::new(false);
        restore_at[slot] = None;
        let [sessions, previous] = held.get_disjoint_mut([slot, 1 - slot]).unwrap();
        let mut started = false;
        let mut failed = false;
        thread::scope(|scope| {
            let audio = scope.spawn(|| unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
                let result = capture_loop(map, cmd, &source, &stop, &signal);
                CoUninitialize();
                result
            });
            let mut empty = false;
            let mut last_song = None;
            let mut last_tree = Instant::now();
            let mut quick_scans = 0u8;
            let mut pids = pids;
            while current() && !audio.is_finished() {
                restore_if_due(previous, &mut restore_at[1 - slot]);
                if last_tree.elapsed() >= Duration::from_secs(1) || quick_scans > 0 {
                    pids = launcher::find_service_process_tree(svc);
                    if pids.first() != Some(&root) {
                        player.select(false);
                        break;
                    }
                    last_tree = Instant::now();
                }
                {
                    let Ok(changed) = sessions.suppress(&pids) else {
                        failed = true;
                        break;
                    };
                    if changed {
                        map.enabled.store(0, Release);
                        sleep(80);
                    }
                    if !player.manual_pause {
                        source.store(sessions.source, Release);
                        map.enabled
                            .store(if sessions.managed() { cmd } else { 0 }, Release);
                    }
                }
                if !current() {
                    break;
                }
                let paused = player.manual_pause;
                let playing = player.was_playing;
                let info = smtc.query(svc, !paused || sync.is_some());
                if !current() {
                    break;
                }
                if let Some(client) = sync.as_mut() {
                    client.update(map, cmd, svc, &info, &smtc);
                    if !current() {
                        break;
                    }
                }
                if player.should_start(&info, signal.load(Acquire)) {
                    // A WebView can create its render process during Play, before SMTC returns.
                    map.enabled.store(0, Release);
                    source.store(0, Release);
                    let mut changed = false;
                    let mut guard = || {
                        if !current() {
                            return None;
                        }
                        if last_tree.elapsed() >= Duration::from_millis(20) {
                            pids = launcher::find_service_process_tree(svc);
                            last_tree = Instant::now();
                            if pids.first() != Some(&root) {
                                return None;
                            }
                        }
                        match sessions.suppress(&pids) {
                            Ok(muted) => {
                                changed |= muted;
                                Some(sessions.managed())
                            }
                            Err(_) => {
                                failed = true;
                                None
                            }
                        }
                    };
                    let accepted = guard().is_some() && smtc.play(svc, || guard().is_some());
                    if accepted {
                        player.requested = Some(Instant::now());
                        started = true;
                        quick_scans = 5;
                        // Keep watching if Play completed before the first audio session appeared.
                        for _ in 0..30 {
                            if guard() != Some(false) {
                                break;
                            }
                            sleep(5);
                        }
                    }
                    if failed || !current() {
                        break;
                    }
                    if changed {
                        sleep(80);
                    }
                    if accepted {
                        continue;
                    }
                }
                if player.manual_pause {
                    map.enabled.store(0, Release);
                    source.store(0, Release);
                    started = false;
                    quick_scans = 0;
                    sleep(200);
                    continue;
                }
                // WebView2 can create its audio process only after Play.
                if paused || !playing && player.was_playing {
                    quick_scans = 5;
                }
                if paused {
                    continue;
                }
                if info.has_track() {
                    empty = false;
                    if last_song.as_ref() != Some(&info)
                        && map.send(
                            cmd,
                            &format!("{}\n{}", info.title.replace(['\n', '\0'], " "), info.artist),
                        )
                    {
                        last_song = Some(info);
                    }
                } else if info.has_session && !empty && !started && !player.was_playing {
                    empty = map.send(cmd, &i18n::msg_select_music(svc, ru));
                }
                quick_scans = if sessions.managed() {
                    0
                } else {
                    quick_scans.saturating_sub(1)
                };
                let waits = if quick_scans > 0 {
                    3
                } else if sync.is_some() {
                    8
                } else {
                    20
                };
                for _ in 0..waits {
                    if !current() || audio.is_finished() {
                        break;
                    }
                    sleep(20);
                }
            }
            map.enabled.store(0, Release);
            stop.store(true, Release);
            failed |= !matches!(audio.join(), Ok(Ok(())));
            map.ready.store(0, Release);
        });
        // Restoring a still-playing session would mix the old station over the new one.
        if !player.manual_pause
            && (sessions.managed() || started || player.was_playing || signal.load(Acquire))
            && (failed && current() || bridge::service(map.request.load(Acquire)) != Some(svc))
            && smtc.pause(svc)
        {
            sleep(100);
            if matches!(
                smtc.query(svc, false).status,
                Some(Status::Paused | Status::Stopped)
            ) {
                restore_at[slot] = Some(Instant::now() + Duration::from_millis(900));
            }
            if failed && current() {
                player.select(false);
            }
        }
        if player.manual_pause {
            restore_at[slot] = Some(Instant::now() + Duration::from_millis(900));
        }
        if failed && current() {
            if !warned {
                warned = map.send(cmd, i18n::msg_capture_failed(ru));
            }
            for _ in 0..20 {
                if !current() {
                    break;
                }
                sleep(50);
            }
        }
    }
}

// SMTC can report Paused before the desktop renderer has drained its last buffers.
pub fn restore_if_due(sessions: &mut Sessions, deadline: &mut Option<Instant>) {
    if deadline.is_some_and(|at| Instant::now() >= at) {
        *sessions = Sessions::default();
        *deadline = None;
    }
}

#[test]
fn restoration_waits_for_queued_desktop_audio() {
    let mut sessions = Sessions::default();
    sessions.source = 123;
    let mut deadline = Some(Instant::now() + Duration::from_secs(1));
    restore_if_due(&mut sessions, &mut deadline);
    assert_eq!(sessions.source, 123);
    deadline = Some(Instant::now());
    restore_if_due(&mut sessions, &mut deadline);
    assert!(!sessions.managed() && deadline.is_none());
}

fn capture_loop(
    map: &Shared,
    cmd: u32,
    source: &AtomicU32,
    stop: &AtomicBool,
    signal: &AtomicBool,
) -> windows_core::Result<()> {
    let current = || map.request.load(Acquire) == cmd && !stop.load(Acquire);
    while current() {
        let pid = source.load(Acquire);
        if pid == 0 {
            sleep(15);
            continue;
        }
        let cap = Capture::open(pid)?;
        map.ready.store(cmd, Release);
        while current() && source.load(Acquire) == pid {
            cap.drain(|samples| {
                if source.load(Acquire) == pid
                    && forward(map, cmd, samples)
                    && !signal.load(Relaxed)
                    && samples.iter().any(|s| s.abs() > DESKTOP * 9. / 32767.)
                {
                    signal.store(true, Release);
                }
            })?;
            sleep(4);
        }
        map.ready.store(0, Release);
    }
    Ok(())
}

pub fn forward(map: &Shared, cmd: u32, samples: &[f32]) -> bool {
    // Never amplify an unattenuated packet during mixer ramps or endpoint changes.
    if map.enabled.load(Acquire) == cmd && samples.iter().all(|s| s.abs() <= DESKTOP * 1.25) {
        map.push(cmd, samples);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(status: Status) -> TrackInfo {
        TrackInfo {
            status: Some(status),
            can_play: true,
            ..Default::default()
        }
    }

    #[test]
    fn temporary_play_failure_does_not_block_the_station() {
        let mut player = Playback::default();
        player.select(false);
        let paused = info(Status::Paused);
        assert!(!paused.has_track());
        assert!(!player.should_start(&TrackInfo::default(), false));
        assert!(!player.should_start(
            &TrackInfo {
                can_play: false,
                ..info(Status::Paused)
            },
            false
        ));
        assert!(!player.should_start(&info(Status::Changing), false));
        assert!(player.should_start(&paused, false));
        assert!(
            player.should_start(&paused, false),
            "the first TryPlayAsync returned false"
        );
        assert!(player.should_start(&paused, false));
        assert!(!player.should_start(&paused, false));
        player.select(false);
        assert!(player.should_start(&paused, false));
    }

    #[test]
    fn accepted_play_without_playback_retries_after_grace() {
        let mut p = Playback::default();
        p.select(false);
        let paused = info(Status::Paused);
        assert!(p.should_start(&paused, false));
        p.requested = Some(Instant::now());
        assert!(!p.should_start(&paused, false));
        p.requested = Some(Instant::now() - Duration::from_secs(2));
        assert!(p.should_start(&paused, false));
        assert!(!p.should_start(&info(Status::Playing), true));
        assert!(!p.should_start(&paused, false));
    }

    #[test]
    fn delayed_pause_after_silent_reentry_is_not_a_manual_pause() {
        let mut player = Playback::default();
        player.select(false);
        assert!(!player.should_start(&info(Status::Playing), false));
        assert!(player.should_start(&info(Status::Paused), false));
        assert!(!player.manual_pause);
        assert!(!player.should_start(&info(Status::Playing), true));
        assert!(!player.should_start(&info(Status::Paused), true));
        assert!(player.manual_pause);
    }

    #[test]
    fn no_repeated_play_after_manual_pause() {
        let mut player = Playback::default();
        player.select(false);
        assert!(player.should_start(&info(Status::Paused), false));
        assert!(!player.should_start(&info(Status::Playing), true));
        assert!(!player.should_start(&info(Status::Changing), false));
        assert!(!player.manual_pause);
        assert!(!player.should_start(&info(Status::Paused), false));
        assert!(player.manual_pause);
        player.select(false);
        assert!(!player.should_start(&info(Status::Paused), false));
        player.select(true);
        assert!(player.should_start(&info(Status::Paused), false));
        assert!(!player.should_start(&info(Status::Playing), true));
        assert!(!player.manual_pause);
    }

    #[test]
    fn unattenuated_packets_do_not_enter_the_radio() {
        let name = format!("RadioTest-{:?}", windows_core::GUID::new().unwrap());
        let map = bridge::Mapping::open(&name, true).unwrap();
        forward(&map, 9, &[DESKTOP, 0.]);
        map.enabled.store(9, Release);
        forward(&map, 9, &[0., -0.5]);
        forward(&map, 9, &[f32::NAN, 0.]);
        forward(&map, 9, &[DESKTOP * 0.5, -DESKTOP * 0.5]);
        let mut out = [0; 2];
        map.read(9, &mut 0, &mut out);
        assert_eq!(out, [16383, -16383]);
    }
}
