//! Shared service credentials, never part of projects, preferences or logs.
use std::sync::{Mutex, OnceLock};
type Slot = OnceLock<Mutex<Option<Option<String>>>>;
struct Credential {
    service: &'static str,
    env: &'static str,
    slot: Slot,
}
impl Credential {
    const fn new(service: &'static str, env: &'static str) -> Self {
        Self { service, env, slot: Slot::new() }
    }
    fn read(&self) -> Option<String> {
        let mut guard = self.slot.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = &*guard {
            return k.clone();
        }
        #[cfg(target_os = "macos")]
        let key = {
            let mut key = None;
            if std::env::var_os("SMOTRI_NO_SAVED_CREDENTIALS").is_none() {
                key = security_framework::passwords::get_generic_password(self.service, "api-key").ok().and_then(|v| String::from_utf8(v).ok());
                if key.is_none() && self.env == "ELEVENLABS_API_KEY" {
                    key = security_framework::passwords::get_generic_password("FilmCraft.Jarvis.ElevenLabs", "api-key")
                        .ok()
                        .and_then(|v| String::from_utf8(v).ok());
                }
            }
            key
        };
        #[cfg(not(target_os = "macos"))]
        let key: Option<String> = {
            let _ = self.service;
            None
        };
        let key = key.or_else(|| std::env::var(self.env).ok()).filter(|v| !v.trim().is_empty());
        *guard = Some(key.clone());
        key
    }
    fn save(&self, value: &str) -> Result<(), String> {
        let value = value.trim();
        if !(20..=512).contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err("Invalid API key".into());
        }
        #[cfg(target_os = "macos")]
        security_framework::passwords::set_generic_password(self.service, "api-key", value.as_bytes()).map_err(|_| "Could not save API key in Keychain")?;
        *self.slot.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner()) = Some(Some(value.into()));
        Ok(())
    }
}
static ELEVEN: Credential = Credential::new("Smotri.Jarvis.ElevenLabs", "ELEVENLABS_API_KEY");
static OPENAI: Credential = Credential::new("Smotri.VerticalVideos.OpenAI", "OPENAI_API_KEY");
static GEMINI: Credential = Credential::new("Smotri.Jarvis.Gemini", "GEMINI_API_KEY");
static GROK: Credential = Credential::new("Smotri.Jarvis.Grok", "XAI_API_KEY");
fn interpreter(provider: &str) -> Option<&'static Credential> {
    match provider {
        "openai" => Some(&OPENAI),
        "gemini" => Some(&GEMINI),
        "grok" => Some(&GROK),
        _ => None,
    }
}
pub fn interpreter_key(provider: &str) -> Option<String> {
    interpreter(provider)?.read()
}
pub fn save_interpreter_key(provider: &str, value: &str) -> Result<(), String> {
    interpreter(provider).ok_or("Unknown interpretation service")?.save(value)
}
pub fn load(openai: bool) -> Option<String> {
    if openai { OPENAI.read() } else { ELEVEN.read() }
}
pub fn save(openai: bool, value: &str) -> Result<(), String> {
    if openai { OPENAI.save(value) } else { ELEVEN.save(value) }
}
