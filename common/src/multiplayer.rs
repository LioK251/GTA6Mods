use crate::ini::Ini;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn utc_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

// ReVIved's launcher sets this only on a multiplayer launch.
pub fn settings(mods: &Path) -> Option<Ini> {
    let server = std::env::var("REVIVED_SERVER").ok()?;
    let ini = Ini::load(&mods.join("MusicSync.ini"));
    enabled(&server, &ini).then_some(ini)
}

fn enabled(server: &str, ini: &Ini) -> bool {
    !server.trim().is_empty()
        && ini
            .get("ReVIvedMP", "Server")
            .is_some_and(|s| s.eq_ignore_ascii_case(server.trim()))
}

#[test]
fn sync_requires_the_configured_multiplayer_launch() {
    let ini = Ini::parse("[ReVIvedMP]\nServer=26.1.2.3:7777");
    assert!(enabled("26.1.2.3:7777", &ini));
    assert!(!enabled("", &ini));
    assert!(!enabled("26.1.2.3:7778", &ini));
    assert!(!enabled("26.1.2.3:7777", &Ini::default()));
}
