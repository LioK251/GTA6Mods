pub use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
};

use crate::i18n::Service;
use windows_future::{AsyncStatus, IAsyncOperation};

fn wait<T: windows_core::RuntimeType + 'static>(op: IAsyncOperation<T>) -> Option<T> {
    for _ in 0..120 {
        if op.Status().ok()? != AsyncStatus::Started {
            return op.GetResults().ok();
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let _ = op.Cancel();
    None
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub status: Option<Status>,
    pub can_play: bool,
    pub has_session: bool,
}

impl TrackInfo {
    pub fn has_track(&self) -> bool {
        !self.title.trim().is_empty()
    }
}

pub struct SmtcController {
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
}

impl SmtcController {
    pub fn new() -> Self {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .ok()
            .and_then(wait);
        Self { manager }
    }

    pub fn ensure_manager(&mut self) {
        if self.manager.is_none() {
            self.manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(wait);
        }
    }

    fn find_session(&self, service: Service) -> Option<GlobalSystemMediaTransportControlsSession> {
        let manager = self.manager.as_ref()?;
        let sessions = manager.GetSessions().ok()?;
        let count = sessions.Size().ok()?;
        let mut fallback = None;
        for i in 0..count {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let Ok(app_id) = session.SourceAppUserModelId() else {
                continue;
            };
            let id = app_id.to_string().to_ascii_lowercase();
            let matched = match service {
                Service::Spotify => id.contains("spotify"),
                Service::YouTubeMusic => id.contains("lazytune") || id.contains("youtubemusic"),
            };
            if matched {
                if session
                    .GetPlaybackInfo()
                    .and_then(|i| i.PlaybackStatus())
                    .ok()
                    == Some(Status::Playing)
                {
                    return Some(session);
                }
                fallback.get_or_insert(session);
            }
        }
        fallback
    }

    pub fn query(&mut self, service: Service, metadata: bool) -> TrackInfo {
        self.ensure_manager();
        let Some(session) = self.find_session(service) else {
            return TrackInfo::default();
        };

        let playback = session.GetPlaybackInfo().ok();
        let status = playback
            .as_ref()
            .and_then(|info| info.PlaybackStatus().ok());
        if !metadata {
            return TrackInfo {
                status,
                has_session: true,
                ..Default::default()
            };
        }
        let can_play = playback
            .and_then(|info| info.Controls().ok())
            .is_some_and(|controls| controls.IsPlayEnabled().unwrap_or(false));

        let (title, artist) = session
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(wait)
            .map(|props| {
                let t = props.Title().map(|s| s.to_string()).unwrap_or_default();
                let a = props.Artist().map(|s| s.to_string()).unwrap_or_default();
                (t, a)
            })
            .unwrap_or_default();

        TrackInfo {
            title,
            artist,
            status,
            can_play,
            has_session: true,
        }
    }

    pub fn play(&mut self, service: Service, mut poll: impl FnMut() -> bool) -> bool {
        self.ensure_manager();
        let Some(op) = self
            .find_session(service)
            .and_then(|s| s.TryPlayAsync().ok())
        else {
            return false;
        };
        for _ in 0..120 {
            if !poll() {
                break;
            }
            if op.Status().ok() != Some(AsyncStatus::Started) {
                return op.GetResults().unwrap_or(false);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let _ = op.Cancel();
        false
    }

    pub fn pause(&mut self, service: Service) -> bool {
        self.ensure_manager();
        let Some(session) = self.find_session(service) else {
            return false;
        };
        session.TryPauseAsync().ok().and_then(wait).unwrap_or(false)
    }
}
