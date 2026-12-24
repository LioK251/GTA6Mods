use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::time::{Duration, Instant};

use gta6_common::vicehook;
use serde_json::{Value, json};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::{PIPE_NOWAIT, PeekNamedPipe, SetNamedPipeHandleState};

const GTA6_APP_ID: u64 = 1445160676522856458;

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;
const MAX_FRAME_LEN: usize = 65_536;
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
const UPDATE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(PartialEq, Debug)]
enum Phase {
    Handshake,
    Ready,
    AwaitingAck,
}

pub struct DiscordIpc {
    pipe: File,
    phase: Phase,
    sent_at: Instant,
    last_sent: Option<String>,
    seq: u64,
    recv_buf: Vec<u8>,
}

impl DiscordIpc {
    pub fn connect() -> Option<Self> {
        (0..10).find_map(|idx| Self::open(&format!(r"\\.\pipe\discord-ipc-{idx}")).ok())
    }

    fn open(name: &str) -> io::Result<Self> {
        let mut pipe = OpenOptions::new().read(true).write(true).open(name)?;
        // All I/O runs on the game script. A stalled client must never block a frame.
        unsafe {
            SetNamedPipeHandleState(HANDLE(pipe.as_raw_handle()), Some(&PIPE_NOWAIT), None, None)?;
        }
        let hello = json!({"v": 1, "client_id": GTA6_APP_ID.to_string()});
        send_frame(&mut pipe, OP_HANDSHAKE, &serde_json::to_vec(&hello)?)?;
        Ok(Self {
            pipe,
            phase: Phase::Handshake,
            sent_at: Instant::now(),
            last_sent: None,
            seq: 0,
            recv_buf: Vec::new(),
        })
    }

    pub fn update(&mut self, details: &str) -> io::Result<()> {
        self.poll()?;
        if self.phase != Phase::Ready {
            if self.sent_at.elapsed() >= REPLY_TIMEOUT {
                return Err(io::Error::other(format!("{:?} timed out", self.phase)));
            }
            return Ok(());
        }
        if let Some(last) = &self.last_sent
            && (last == details || self.sent_at.elapsed() < UPDATE_INTERVAL)
        {
            return Ok(());
        }
        self.set_activity(json!({
            "type": 0,
            "details": details
        }))?;
        self.phase = Phase::AwaitingAck;
        self.last_sent = Some(details.to_owned());
        self.sent_at = Instant::now();
        Ok(())
    }

    fn set_activity(&mut self, activity: Value) -> io::Result<()> {
        self.seq += 1;
        let body = json!({
            "cmd": "SET_ACTIVITY",
            "args": {"pid": std::process::id(), "activity": activity},
            "nonce": self.seq.to_string()
        });
        send_frame(&mut self.pipe, OP_FRAME, &serde_json::to_vec(&body)?)
    }

    fn poll(&mut self) -> io::Result<()> {
        let mut avail = 0u32;
        unsafe {
            PeekNamedPipe(
                HANDLE(self.pipe.as_raw_handle()),
                None,
                0,
                None,
                Some(&mut avail),
                None,
            )?;
        }
        if avail == 0 {
            return Ok(());
        }
        let old_len = self.recv_buf.len();
        self.recv_buf
            .resize(old_len + (avail as usize).min(MAX_FRAME_LEN), 0);
        let read = self.pipe.read(&mut self.recv_buf[old_len..])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.recv_buf.truncate(old_len + read);

        let mut remaining = self.recv_buf.as_slice();
        while remaining.len() >= 8 {
            let op = u32::from_le_bytes(remaining[0..4].try_into().unwrap());
            let len = u32::from_le_bytes(remaining[4..8].try_into().unwrap()) as usize;
            if len > MAX_FRAME_LEN {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if remaining.len() < 8 + len {
                break;
            }
            let payload = &remaining[8..8 + len];
            remaining = &remaining[8 + len..];
            match op {
                OP_PING => send_frame(&mut self.pipe, OP_PONG, payload)?,
                OP_FRAME | OP_CLOSE => {
                    let frame: Value = serde_json::from_slice(payload)?;
                    if op == OP_CLOSE || frame["evt"] == "ERROR" {
                        let code = frame["data"]["code"]
                            .as_i64()
                            .or_else(|| frame["code"].as_i64());
                        return Err(io::Error::other(format!(
                            "Discord rejected {:?}, code {}",
                            self.phase,
                            code.unwrap_or(0)
                        )));
                    }
                    if self.phase == Phase::Handshake && frame["evt"] == "READY" {
                        vicehook::log("DiscordPresence", "Discord IPC READY");
                        self.phase = Phase::Ready;
                    } else if self.phase == Phase::AwaitingAck
                        && frame["cmd"] == "SET_ACTIVITY"
                        && frame["evt"].is_null()
                        && frame["nonce"].as_str().and_then(|s| s.parse::<u64>().ok())
                            == Some(self.seq)
                    {
                        if self.seq == 1 {
                            vicehook::log("DiscordPresence", "Discord acknowledged SET_ACTIVITY");
                        }
                        self.phase = Phase::Ready;
                    }
                }
                _ => {}
            }
        }
        self.recv_buf.drain(..self.recv_buf.len() - remaining.len());
        Ok(())
    }
}

impl Drop for DiscordIpc {
    fn drop(&mut self) {
        if self.last_sent.is_some() {
            let _ = self.set_activity(Value::Null);
        }
    }
}

fn send_frame(pipe: &mut File, opcode: u32, payload: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&opcode.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    pipe.write_all(&frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS};
    use windows::core::PCWSTR;

    fn mock() -> (File, DiscordIpc) {
        let name = format!(
            r"\\.\pipe\ClubModsTest-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        );
        let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
        let server = unsafe {
            let handle = CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                4096,
                4096,
                0,
                None,
            );
            assert!(!handle.is_invalid());
            File::from_raw_handle(handle.0)
        };
        let client = DiscordIpc::open(&name).unwrap();
        (server, client)
    }

    fn receive(pipe: &mut File, expected: u32) -> Vec<u8> {
        let mut header = [0; 8];
        pipe.read_exact(&mut header).unwrap();
        assert_eq!(header[..4], expected.to_le_bytes());
        let len = u32::from_le_bytes(header[4..].try_into().unwrap());
        assert!(len as usize <= MAX_FRAME_LEN);
        let mut body = vec![0; len as usize];
        pipe.read_exact(&mut body).unwrap();
        body
    }

    #[test]
    fn waits_for_matching_ack_and_clears_on_unload() -> io::Result<()> {
        let (mut server, mut client) = mock();
        let hello: Value = serde_json::from_slice(&receive(&mut server, OP_HANDSHAKE))?;
        assert_eq!(hello["client_id"], GTA6_APP_ID.to_string());
        let ready = br#"{ "evt" : "READY" }"#;
        server.write_all(&OP_FRAME.to_le_bytes())?;
        server.write_all(&(ready.len() as u32).to_le_bytes())?;
        server.write_all(&ready[..3])?;
        client.update("In Leonida")?;
        assert_eq!(client.phase, Phase::Handshake);
        server.write_all(&ready[3..])?;
        send_frame(&mut server, OP_PING, &[0xff, 0])?;
        let details = "In Vice City";
        client.update(details)?;
        assert_eq!(receive(&mut server, OP_PONG), [0xff, 0]);
        let request: Value = serde_json::from_slice(&receive(&mut server, OP_FRAME))?;
        assert_eq!(request["cmd"], "SET_ACTIVITY");
        assert_eq!(request["args"]["activity"]["details"], details);
        assert_eq!(
            request["args"]["activity"],
            json!({"type":0,"details":"In Vice City"})
        );
        assert_eq!(request["nonce"], "1");
        send_frame(
            &mut server,
            OP_FRAME,
            br#"{"cmd":"SET_ACTIVITY","nonce":"0"}"#,
        )?;
        client.update(details)?;
        assert_eq!(client.phase, Phase::AwaitingAck);
        send_frame(
            &mut server,
            OP_FRAME,
            br#"{"cmd":"SET_ACTIVITY","evt":null,"nonce":"1"}"#,
        )?;
        client.update("In Port Gellhorn")?;
        assert_eq!(client.phase, Phase::Ready);
        client.sent_at -= UPDATE_INTERVAL;
        client.update(details)?;
        client.update("In Port Gellhorn")?;
        let next: Value = serde_json::from_slice(&receive(&mut server, OP_FRAME))?;
        assert_eq!(next["args"]["activity"]["details"], "In Port Gellhorn");
        assert_eq!(next["nonce"], "2");
        drop(client);
        let clear: Value = serde_json::from_slice(&receive(&mut server, OP_FRAME))?;
        assert_eq!(clear["args"].get("activity"), Some(&Value::Null));
        Ok(())
    }

    #[test]
    fn failed_or_missing_ack_requires_reconnect() -> io::Result<()> {
        for error in [true, false] {
            let (mut server, mut client) = mock();
            send_frame(&mut server, OP_FRAME, br#"{"evt":"READY"}"#)?;
            client.update("In Port Gellhorn")?;
            if error {
                send_frame(
                    &mut server,
                    OP_FRAME,
                    br#"{"evt":"ERROR","data":{"code":4000},"nonce":"1"}"#,
                )?;
            } else {
                client.sent_at -= REPLY_TIMEOUT;
            }
            let err = client.update("In Port Gellhorn").unwrap_err().to_string();
            assert!(err.contains(if error { "4000" } else { "timed out" }));
        }
        Ok(())
    }
}
