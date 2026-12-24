use crate::bridge::coords;
use gta6_common::{ini::Ini, multiplayer::utc_ms, natives::Vec3};

use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

pub const RADIO: u16 = 27778;
pub const RANGE: f32 = 32.0;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Song {
    pub vehicle: u64,
    pub service: u8,
    pub title: String,
    pub artist: String,
    pub sent: u64,
    pub position: u64,
    pub playing: bool,
}

impl Song {
    pub fn at(&self, now: u64) -> u64 {
        self.position
            + if self.playing {
                now.saturating_sub(self.sent)
            } else {
                0
            }
    }

    pub fn distance(&self, listener: Vec3) -> f32 {
        let p = coords(self.vehicle);
        ((p.x - listener.x).powi(2) + (p.y - listener.y).powi(2) + (p.z - listener.z).powi(2))
            .sqrt()
    }

    fn valid(&self, now: u64) -> bool {
        self.vehicle >> 48 == 3
            && matches!(self.service, 1..=3)
            && self.sent.abs_diff(now) <= 1500
            && self.position < 86_400_000
            && !self.title.trim().is_empty()
            && [&self.title, &self.artist]
                .iter()
                .all(|s| s.len() <= 300 && !s.chars().any(char::is_control))
    }
}

pub struct Peers {
    socket: UdpSocket,
    others: Vec<(Ipv4Addr, Option<Song>)>,
    room: Option<[u8; 32]>,
    heartbeat: u64,
}

fn private(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_private() || (a == 100 && (64..128).contains(&b)) || a == 26 || ip.is_loopback()
}

fn room(ini: &Ini) -> Option<(Ipv4Addr, [u8; 32])> {
    if !ini.get("ReVIvedMP", "Peers")?.eq_ignore_ascii_case("auto") {
        return None;
    }
    let (addr, _) = ini.get("ReVIvedMP", "Server")?.split_once(':')?;
    let ip = addr.parse::<Ipv4Addr>().ok()?;
    let key = ini.get("ReVIvedMP", "Room")?.as_bytes();
    if !private(ip) || !key.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    Some((ip, key.try_into().ok()?))
}

pub struct Relay {
    socket: UdpSocket,
    key: [u8; 32],
    members: [Option<(SocketAddr, std::time::Instant)>; 3],
}
impl Relay {
    pub fn host(ini: &Ini) -> Option<Self> {
        let (ip, key) = room(ini)?;
        let socket = UdpSocket::bind((ip, RADIO)).ok()?;
        socket.set_nonblocking(true).ok()?;
        Some(Self {
            socket,
            key,
            members: [None; 3],
        })
    }
    // The room key stays inside the private VPN. Never forward a file, URL or command.
    pub fn poll(&mut self) {
        let mut buf = [0u8; 1057];
        for _ in 0..32 {
            let Ok((n, addr)) = self.socket.recv_from(&mut buf) else {
                break;
            };
            if !(32..=1056).contains(&n) || buf[..32] != self.key {
                continue;
            }
            if n > 32
                && !serde_json::from_slice::<Song>(&buf[32..n]).is_ok_and(|s| s.valid(utc_ms()))
            {
                continue;
            }
            let Some(slot) = self
                .members
                .iter()
                .position(|m| m.is_some_and(|(a, _)| a == addr))
                .or_else(|| {
                    self.members
                        .iter()
                        .position(|m| m.is_none_or(|(_, t)| t.elapsed().as_secs() >= 5))
                })
            else {
                continue;
            };
            self.members[slot] = Some((addr, std::time::Instant::now()));
            if n == 32 {
                continue;
            }
            buf[31] = slot as u8;
            for (other, t) in self.members.iter().flatten() {
                if *other != addr && t.elapsed().as_secs() < 5 {
                    let _ = self.socket.send_to(&buf[31..n], other);
                }
            }
        }
    }
}

impl Peers {
    // Bind only a listed LAN/VPN interface. The VPN provides peer authentication.
    pub fn open(ini: &Ini) -> Option<Self> {
        if let Some((ip, key)) = room(ini) {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
            socket.connect((ip, RADIO)).ok()?;
            socket.set_nonblocking(true).ok()?;
            return Some(Self {
                socket,
                others: vec![(ip, None); 3],
                room: Some(key),
                heartbeat: 0,
            });
        }
        let mut ips = ini
            .get("ReVIvedMP", "Peers")?
            .split(',')
            .map(|s| s.trim().parse::<Ipv4Addr>())
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        ips.sort_unstable();
        ips.dedup();
        if !(2..=8).contains(&ips.len()) || !ips.iter().copied().all(private) {
            return None;
        }
        let (me, socket) = ips
            .iter()
            .find_map(|&ip| Some((ip, UdpSocket::bind((ip, RADIO)).ok()?)))?;
        socket.set_nonblocking(true).ok()?;
        let others = ips
            .into_iter()
            .filter(|ip| *ip != me)
            .map(|ip| (ip, None))
            .collect();
        Some(Self {
            socket,
            others,
            room: None,
            heartbeat: 0,
        })
    }

    pub fn publish(&self, song: &Song) {
        if !song.valid(utc_ms()) {
            return;
        }
        if let Ok(bytes) = serde_json::to_vec(song)
            && bytes.len() <= 1024
        {
            if let Some(key) = self.room {
                let _ = self.socket.send(&[&key[..], &bytes].concat());
                return;
            }
            for (ip, _) in &self.others {
                let _ = self.socket.send_to(&bytes, (*ip, RADIO));
            }
        }
    }

    pub fn closest(&mut self, listener: Vec3, range: f32) -> Option<&Song> {
        let now = utc_ms();
        if let Some(key) = self.room
            && now.abs_diff(self.heartbeat) >= 700
        {
            let _ = self.socket.send(&key);
            self.heartbeat = now;
        }
        let mut bytes = [0; 1026];
        for _ in 0..32 {
            let Ok((n, addr)) = self.socket.recv_from(&mut bytes) else {
                break;
            };
            let (entry, offset) = if self.room.is_some() && n > 1 {
                (self.others.get_mut(bytes[0] as usize), 1)
            } else {
                (
                    self.others
                        .iter_mut()
                        .find(|(ip, _)| addr == SocketAddr::from((*ip, RADIO))),
                    0,
                )
            };
            if n - offset <= 1024
                && let Some((_, prev)) = entry
                && let Ok(song) = serde_json::from_slice::<Song>(&bytes[offset..n])
                && song.valid(now)
                && prev.as_ref().is_none_or(|p| p.sent < song.sent)
            {
                *prev = Some(song);
            }
        }
        self.others
            .iter()
            .filter_map(|(_, s)| s.as_ref())
            .filter(|s| now.abs_diff(s.sent) < 1000 && s.distance(listener) < range)
            .min_by(|a, b| a.distance(listener).total_cmp(&b.distance(listener)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::pose;
    #[test]
    fn private_room_limits_members_and_rejects_wrong_key() {
        let address = std::env::var("GTA6MODS_TEST_HOST").unwrap_or_else(|_| "127.0.0.9".into());
        let cfg = |key: char| {
            Ini::parse(&format!(
                "[ReVIvedMP]\nServer={address}:7777\nPeers=auto\nRoom={}",
                key.to_string().repeat(32)
            ))
        };
        let mut relay = Relay::host(&cfg('a')).unwrap();
        let pos = Vec3::new(1., 2., 3.);
        let tick = |relay: &mut Relay| {
            std::thread::sleep(std::time::Duration::from_millis(25));
            relay.poll();
        };
        let mut bad = Peers::open(&cfg('b')).unwrap();
        bad.closest(pos, RANGE);
        tick(&mut relay);
        assert!(relay.members.iter().all(Option::is_none));
        let mut group = [0; 4].map(|_| Peers::open(&cfg('a')).unwrap());
        for client in &mut group {
            client.closest(pos, RANGE);
            tick(&mut relay);
        }
        assert!(relay.members.iter().all(Option::is_some));
        let song = Song {
            vehicle: pose(pos, true),
            service: 3,
            title: "Local FM".into(),
            artist: String::new(),
            sent: utc_ms(),
            position: 32000,
            playing: true,
        };
        group[0].publish(&song);
        tick(&mut relay);
        std::thread::sleep(std::time::Duration::from_millis(25));
        for (i, client) in group.iter_mut().enumerate() {
            assert_eq!(
                client.closest(pos, RANGE).map(|s| s.service),
                if i == 1 || i == 2 { Some(3) } else { None }
            );
        }
        assert!(bad.closest(pos, RANGE).is_none());
    }

    #[test]
    fn four_clients_receive_nearest_driver_only_from_listed_peers() {
        let ips = [1, 2, 3, 4].map(|last| Ipv4Addr::new(127, 0, 0, last));
        let mut clients = ips.map(|me| {
            let socket = UdpSocket::bind((me, RADIO)).unwrap();
            socket.set_nonblocking(true).unwrap();
            Peers {
                socket,
                room: None,
                heartbeat: 0,
                others: ips
                    .into_iter()
                    .filter(|ip| *ip != me)
                    .map(|ip| (ip, None))
                    .collect(),
            }
        });
        let pos = Vec3::new(-679., 483., 15.);
        let far = Vec3::new(-600., 483., 15.);
        let mut song = Song {
            vehicle: pose(pos, true),
            service: 2,
            title: "Example".into(),
            artist: "Artist".into(),
            sent: utc_ms(),
            position: 32000,
            playing: true,
        };
        clients[0].publish(&song);
        std::thread::sleep(std::time::Duration::from_millis(20));
        for player in &mut clients[1..] {
            assert_eq!(player.closest(pos, RANGE).unwrap().position, 32000);
            assert!(player.closest(far, RANGE).is_none());
        }
        song.position = 42000;
        song.vehicle = pose(far, true);
        song.sent = utc_ms();
        clients[1].publish(&song);
        let stranger = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        song.position = 1;
        song.sent += 1;
        stranger
            .send_to(&serde_json::to_vec(&song).unwrap(), (ips[2], RADIO))
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(clients[2].closest(far, RANGE).unwrap().position, 42000);
        assert_eq!(clients[2].closest(pos, RANGE).unwrap().position, 32000);
    }

    #[test]
    fn stale_and_invalid_beacons_are_rejected() {
        let pos = Vec3::new(-679., 483., 15.);
        assert_eq!(coords(pose(pos, false)), pos);
        let mut s = Song {
            vehicle: pose(pos, true),
            service: 1,
            title: "Test".into(),
            artist: String::new(),
            sent: 2000,
            position: 24000,
            playing: true,
        };
        assert!(s.valid(2000));
        assert_eq!(s.at(2250), 24250);
        assert!(!s.valid(4000));
        s.playing = false;
        assert_eq!(s.at(2250), 24000);
        s.vehicle = pose(pos, false);
        assert!(!s.valid(2000));
        assert!(!private(Ipv4Addr::new(8, 8, 8, 8)));
    }
}
