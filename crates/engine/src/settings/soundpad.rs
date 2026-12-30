//! SoundPad's library lives in user preferences, never in the project or a cloud account.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Smotri,
    MyInstants,
    Openverse,
    Local,
    Favorites,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sound {
    pub id: String,
    pub title: String,
    pub url: String,
    pub source: Source,
    pub credit: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SoundPadPrefs {
    pub add_to_timeline: bool,
    pub source: Source,
    pub folders: Vec<PathBuf>,
    pub favorites: Vec<Sound>,
}

impl Default for SoundPadPrefs {
    fn default() -> Self {
        Self { add_to_timeline: true, source: Source::Smotri, folders: Vec::new(), favorites: Vec::new() }
    }
}

pub const MAX_FOLDERS: usize = 32;
pub const MAX_FAVORITES: usize = 500;

pub(super) fn validate(key: &str, value: &Value) -> Result<(), String> {
    let path_ok = |s: &str| s.len() <= 4096 && !s.chars().any(char::is_control) && Path::new(s).is_absolute();
    match key {
        "soundpad.folders" => {
            let folders = value.as_array().filter(|v| v.len() <= MAX_FOLDERS).ok_or("Expected up to 32 SoundPad folders")?;
            let mut seen = HashSet::new();
            for entry in folders {
                let path = entry.as_str().filter(|path| path_ok(path)).ok_or("Expected an absolute SoundPad folder path")?;
                if !seen.insert(Path::new(path)) {
                    return Err("Duplicate SoundPad folder".into());
                }
            }
        }
        "soundpad.favorites" => {
            // Validate borrowed JSON before deserialization. The native host independently
            // validates provider URLs and folder containment on each read.
            let sounds = value.as_array().filter(|v| v.len() <= MAX_FAVORITES).ok_or("Expected up to 500 favorite sounds")?;
            let mut seen = HashSet::new();
            for entry in sounds {
                let Some(fields) = entry.as_object().filter(|o| o.len() == 5) else { return Err("Invalid SoundPad favorite".into()) };
                let field = |key: &str, limit: usize| {
                    fields.get(key).and_then(Value::as_str).filter(|s| s.len() <= limit && !s.chars().any(char::is_control)).ok_or("Invalid favorite field")
                };
                let id = field("id", 200)?;
                let url = field("url", 4096)?;
                let source = field("source", 16)?;
                field("credit", 1024)?;
                if id.is_empty() || field("title", 1024)?.trim().is_empty() || !seen.insert((source, id)) {
                    return Err("Empty or duplicate favorite sound".into());
                }
                match source {
                    "local" if path_ok(url) => {}
                    "smotri" | "openverse" if url.starts_with("https://") => {}
                    _ => return Err("Invalid favorite sound source".into()),
                }
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::autosave::Preferences;
    use serde_json::json;

    #[test]
    fn old_and_malformed_sound_settings_preserve_unrelated_values() {
        let p = Preferences::from_value(json!({"soundpad":{"addToTimeline":false}}));
        assert_eq!(p.soundpad.source, super::Source::Smotri);
        assert!(!p.soundpad.add_to_timeline);
        let mut p = Preferences::from_value(json!({"general":{"interfaceLanguage":"ru"},
            "soundpad":{"folders":[null],"favorites":[{"url":"file:///bad"}],"source":"unknown","addToTimeline":false}}));
        assert_eq!(p.general.interface_language, "ru");
        assert!(!p.soundpad.add_to_timeline);
        assert!(p.soundpad.folders.is_empty() && p.soundpad.favorites.is_empty());
        assert!(p.set("soundpad.folders", json!(["../"])).is_err());
        assert!(p.set("soundpad.source", json!("unknown")).is_err());
        let sound = json!({"source":"smotri","id":"a","url":"https://smotri.cc/sounds/a.wav","title":"A","credit":""});
        assert!(p.set("soundpad.favorites", json!([sound, sound])).is_err());
        assert!(p.set("soundpad.favorites", json!(vec![sound.clone(); super::MAX_FAVORITES + 1])).is_err());
        p.set("soundpad.favorites", json!([sound])).unwrap();
        p.set("soundpad.source", json!("favorites")).unwrap();
        assert_eq!(Preferences::from_value(p.to_value()).soundpad, p.soundpad);
    }
}
