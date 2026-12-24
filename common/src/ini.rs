use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Default, Clone)]
pub struct Ini {
    values: HashMap<String, String>,
}

impl Ini {
    pub fn load(path: &Path) -> Self {
        let Ok(content) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&content)
    }

    pub fn parse(content: &str) -> Self {
        let mut values = HashMap::new();
        let mut section = String::new();
        for raw in content.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                section = line[1..line.len() - 1].trim().to_ascii_lowercase();
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = if section.is_empty() {
                    k.trim().to_ascii_lowercase()
                } else {
                    format!("{}.{}", section, k.trim().to_ascii_lowercase())
                };
                values.insert(key, v.trim().to_string());
            }
        }
        Self { values }
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        let full = format!(
            "{}.{}",
            section.to_ascii_lowercase(),
            key.to_ascii_lowercase()
        );
        self.values.get(&full).map(String::as_str)
    }

    pub fn get_bool(&self, section: &str, key: &str, default: bool) -> bool {
        match self
            .get(section, key)
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("1" | "true" | "yes" | "on") => true,
            Some("0" | "false" | "no" | "off") => false,
            _ => default,
        }
    }

    pub fn get_f32(&self, section: &str, key: &str, default: f32) -> f32 {
        self.get(section, key)
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ini_parses_sections_and_types() {
        let ini = Ini::parse("[Clubs]\nEnabled = true\nVolume = 0.85\n");
        assert!(ini.get_bool("Clubs", "Enabled", false));
        assert!((ini.get_f32("Clubs", "Volume", 1.0) - 0.85).abs() < 1e-6);
    }
}
