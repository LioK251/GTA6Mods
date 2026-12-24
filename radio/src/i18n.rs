#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Spotify,
    YouTubeMusic,
    Local,
}

impl Service {
    pub fn app_display(self) -> &'static str {
        match self {
            Service::Local => "Local FM",
            Service::Spotify => "Spotify",
            Service::YouTubeMusic => "YouTube Music (LazyTune)",
        }
    }
}

pub fn msg_launching(service: Service, russian: bool) -> String {
    if russian {
        format!("Запуск {}...", service.app_display())
    } else {
        format!("Launching {}...", service.app_display())
    }
}

pub fn msg_select_music(service: Service, russian: bool) -> String {
    if russian {
        format!("Выберите музыку в {}", service.app_display())
    } else {
        format!("Select music in {}", service.app_display())
    }
}

pub fn msg_launch_failed(service: Service, russian: bool) -> String {
    if russian {
        format!("Запустите {} для прослушивания", service.app_display())
    } else {
        format!("Launch {} to listen", service.app_display())
    }
}

pub fn msg_capture_failed(russian: bool) -> &'static str {
    if russian {
        "Не удалось подключить звук плеера к радио"
    } else {
        "Failed to connect player audio to the radio"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilingual_messages() {
        assert!(msg_select_music(Service::Spotify, true).contains("Выберите музыку"));
        assert!(msg_select_music(Service::Spotify, false).contains("Select music"));
        assert!(msg_select_music(Service::YouTubeMusic, true).contains("LazyTune"));
    }
}
