use crate::{
    bridge::Shared,
    i18n::Service,
    launcher,
    session::Sessions,
    smtc::{SmtcController, Status, TrackInfo},
};
use crate::{
    bridge::{DRIVER, coords},
    peers::{Peers, RANGE, Song},
};
use gta6_common::multiplayer::{self as mp, utc_ms};
use std::{
    sync::atomic::Ordering::{Acquire, Release},
    time::{Duration, Instant},
};

pub struct RadioSync {
    pub peers: Peers,
    last_seek: Option<Instant>,
    notice: String,
    listen: bool,
    enabled: [bool; 3],
    retry: Option<Instant>,
    paused: Option<(u8, String, String)>,
}

impl RadioSync {
    pub fn open(radio: &gta6_common::ini::Ini, map: &Shared) -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let ini = mp::settings(exe.parent()?.parent()?)?;
        let peers = Peers::open(&ini).or_else(|| {
            if ini.get("ReVIvedMP", "Peers").is_some_and(|s| !s.is_empty()) {
                map.send(
                    0,
                    "Radio sync unavailable. Check your VPN, Peers and UDP port 27778.",
                );
            }
            None
        })?;
        Some(Self {
            peers,
            listen: ini.get_bool("ReVIvedMP", "Nearby", true),
            enabled: ["Spotify", "YouTubeMusic", "LocalFM"]
                .map(|key| radio.get_bool("Stations", key, true)),
            retry: None,
            paused: None,
            last_seek: None,
            notice: String::new(),
        })
    }

    // Only a matching track that the listener already opened and paused can be armed.
    pub fn nearby(
        &mut self,
        map: &Shared,
        cmd: u32,
        smtc: &mut SmtcController,
        held: &mut [Sessions; 2],
        restore: &mut [Option<Instant>; 2],
    ) {
        let listener = map.listener.load(Acquire);
        if !self.listen
            || listener == 0
            || !fresh(map)
            || self.retry.is_some_and(|t| Instant::now() < t)
        {
            return;
        }
        let Some(song) = self
            .peers
            .closest(coords(listener), RANGE)
            .filter(|s| s.playing)
            .cloned()
        else {
            self.paused = None;
            self.notice.clear();
            return;
        };
        if song.service == 3 {
            if self.enabled[2] {
                crate::local::play(map, cmd, Some(&mut self.peers), true, || {
                    for (session, deadline) in held.iter_mut().zip(restore.iter_mut()) {
                        crate::worker::restore_if_due(session, deadline);
                    }
                });
            }
            return;
        }
        let svc = if song.service == 1 {
            Service::Spotify
        } else {
            Service::YouTubeMusic
        };
        let slot = svc as usize;
        let key = (song.service, song.artist.clone(), song.title.clone());
        if !self.enabled[slot] || self.paused.as_ref() == Some(&key) {
            return;
        }
        self.retry = Some(Instant::now() + Duration::from_millis(600));
        let info = smtc.query(svc, true);
        if !matches_track(&song, svc, &info) {
            let message = format!(
                "Nearby {}: {} - {}",
                svc.app_display(),
                song.artist,
                song.title
            );
            if self.notice != message && map.send(cmd, &message) {
                self.notice = message;
            }
            return;
        }
        if info.status != Some(Status::Paused) || !info.can_play {
            return;
        }
        self.notice.clear();
        let current =
            || map.request.load(Acquire) == cmd && map.listener.load(Acquire) != 0 && fresh(map);
        let pids = launcher::find_service_process_tree(svc);
        if pids.is_empty() || !current() {
            return;
        }
        let sessions = &mut held[slot];
        restore[slot] = Some(Instant::now() + Duration::from_millis(450));
        if sessions.suppress(&pids).is_err() || !sessions.prepared() || !current() {
            return;
        }
        let target = song.at(utc_ms());
        if !smtc.seek(svc, target)
            && smtc
                .position(svc, false)
                .is_none_or(|p| p.abs_diff(target) > 350)
        {
            self.retry = Some(Instant::now() + Duration::from_secs(4));
            map.send(cmd, "Nearby radio needs a player that supports seeking.");
            return;
        }
        if !current() || !smtc.play(svc, || current() && sessions.suppress(&pids).is_ok()) {
            return;
        }
        let mut gain = 0.;
        let mut check = Instant::now();
        let mut last_seek = check;
        let mut pids = pids;
        let mut ours = true;
        while current() {
            let pos = coords(map.listener.load(Acquire));
            let Some(active) = self
                .peers
                .closest(pos, RANGE)
                .filter(|s| s.playing && matches_track(s, svc, &info))
            else {
                break;
            };
            if check.elapsed() >= Duration::from_millis(350) {
                check = Instant::now();
                let local = smtc.query(svc, true);
                if !matches_track(active, svc, &local) {
                    ours = false;
                    break;
                }
                if local.status != Some(Status::Playing) {
                    self.paused = Some(key);
                    ours = false;
                    break;
                }
                pids = launcher::find_service_process_tree(svc);
                if last_seek.elapsed() >= Duration::from_secs(4)
                    && let Some(local) = smtc.position(svc, true)
                {
                    let expected = active.at(utc_ms());
                    if local.abs_diff(expected) > 350 && current() {
                        smtc.seek(svc, expected);
                        last_seek = Instant::now();
                    }
                }
            }
            gain += (nearby_gain(active.distance(pos)) - gain) * 0.32;
            if sessions.set_gain(&pids, gain).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = sessions.suppress(&pids);
        if ours && crate::bridge::service(map.request.load(Acquire)) != Some(svc) {
            smtc.pause(svc);
        }
        restore[slot] = Some(Instant::now() + Duration::from_millis(900));
    }

    pub fn update(
        &mut self,
        map: &Shared,
        cmd: u32,
        svc: Service,
        info: &TrackInfo,
        smtc: &SmtcController,
    ) {
        let vehicle = if fresh(map) {
            map.vehicle.load(Acquire)
        } else {
            0
        };
        let playing = info.status == Some(Status::Playing);
        let mute = if vehicle & DRIVER != 0 {
            if info.has_track()
                && let Some(position) = smtc.position(svc, playing)
            {
                self.peers.publish(&Song {
                    vehicle,
                    service: svc as u8 + 1,
                    title: info.title.clone(),
                    artist: info.artist.clone(),
                    sent: utc_ms(),
                    position,
                    playing,
                });
            }
            false
        } else if vehicle != 0
            && let Some(song) = self
                .peers
                .closest(coords(vehicle), 8.)
                .filter(|s| self.enabled[s.service as usize - 1])
        {
            if !matches_track(song, svc, info) {
                let message = format!("Driver's radio: {} - {}", song.artist, song.title);
                if self.notice != message && map.send(cmd, &message) {
                    self.notice = message;
                }
                true
            } else {
                self.notice.clear();
                if playing
                    && song.playing
                    && self
                        .last_seek
                        .is_none_or(|at| at.elapsed() >= Duration::from_secs(4))
                    && let Some(position) = smtc.position(svc, playing)
                {
                    let target = song.at(utc_ms());
                    if target.abs_diff(position) > 350 && map.request.load(Acquire) == cmd {
                        self.last_seek = Some(Instant::now());
                        if !smtc.seek(svc, target) {
                            map.send(cmd, "Radio sync: the player declined seeking.");
                        }
                    }
                }
                !song.playing
            }
        } else {
            self.notice.clear();
            false
        };
        map.sync_mute.store(if mute { cmd } else { 0 }, Release);
    }
}

pub fn fresh(map: &Shared) -> bool {
    utc_ms().abs_diff(map.updated.load(Acquire)) < 300
}

pub fn nearby_gain(distance: f32) -> f32 {
    0.14 * (1. - distance / RANGE).clamp(0., 1.).powi(2)
}

#[test]
fn nearby_audio_fades_with_distance_and_never_reaches_full_volume() {
    assert_eq!(nearby_gain(0.), 0.14);
    assert!(nearby_gain(5.) > nearby_gain(15.));
    assert_eq!(nearby_gain(RANGE), 0.);
    assert_eq!(nearby_gain(100.), 0.);
}

fn matches_track(song: &Song, svc: Service, info: &TrackInfo) -> bool {
    song.service == svc as u8 + 1
        && info.has_track()
        && song.title.trim().eq_ignore_ascii_case(info.title.trim())
        && song.artist.trim().eq_ignore_ascii_case(info.artist.trim())
}

#[test]
fn never_seek_a_different_service_track_or_artist() {
    let s = Song {
        vehicle: 0,
        service: 2,
        title: "title".into(),
        artist: "artist".into(),
        sent: 1000,
        position: 2000,
        playing: true,
    };
    let mut info = TrackInfo {
        title: "Title".into(),
        artist: "Artist".into(),
        ..Default::default()
    };
    assert!(matches_track(&s, Service::YouTubeMusic, &info));
    assert!(!matches_track(&s, Service::Spotify, &info));
    info.artist = "someone else".into();
    assert!(!matches_track(&s, Service::YouTubeMusic, &info));
}
