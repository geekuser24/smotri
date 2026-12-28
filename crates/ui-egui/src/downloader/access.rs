//! Optional, explicit per-link overrides. Never serialized or exposed via inspection.
use super::{Downloader, DownloaderPrefs, FilmcraftApp, i18n};
use std::sync::Arc;
pub(super) const BROWSERS: &[(&str, &str)] = &[
    ("chrome", "Chrome"),
    ("safari", "Safari"),
    ("firefox", "Firefox"),
    ("edge", "Edge"),
    ("brave", "Brave"),
    ("chromium", "Chromium"),
    ("opera", "Opera"),
    ("vivaldi", "Vivaldi"),
];

pub(super) enum Access {
    Browser(&'static str),
    Pasted(Arc<str>),
    Off,
}

impl Downloader {
    pub(super) fn drop_check(&mut self) {
        self.info = None;
        self.checked_url.clear();
        self.quality.clear();
        self.status.clear();
        self.progress = 0.;
    }
    pub(super) fn change_link(&mut self, url: String) {
        if self.url.trim() != url.trim() {
            self.drop_check();
            if !matches!(self.access, Some(Access::Browser(_) | Access::Off)) || host(self.url.trim()).is_some() {
                self.access = None;
            }
        }
        self.url = url;
    }
    pub(super) fn request(&self, mut prefs: DownloaderPrefs) -> (DownloaderPrefs, Option<Arc<str>>) {
        let mut pasted = None;
        match &self.access {
            Some(Access::Pasted(text)) => {
                prefs.cookie_source = "none".into();
                pasted = Some(text.clone());
            }
            Some(Access::Browser(name)) => prefs.cookie_source = (*name).into(),
            Some(Access::Off) => prefs.cookie_source = "none".into(),
            None => return (prefs, None),
        }
        prefs.cookie_file.clear();
        (prefs, pasted)
    }
}

/// Parse the authority once. In particular never reinterpret an ambiguous
/// backslash, userinfo, trailing junk in a port, or a newline as a cookie host.
pub(super) fn host(url: &str) -> Option<&str> {
    if url.len() > 8192 || url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let (name, suffix) = if let Some(v) = authority.strip_prefix('[') {
        let (ip, end) = v.split_once(']')?;
        ip.parse::<std::net::Ipv6Addr>().ok()?;
        (ip, end)
    } else {
        let name = authority.split(':').next()?;
        if name.len() > 253
            || !name.split('.').all(|part| {
                !part.is_empty()
                    && part.len() <= 63
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        {
            return None;
        }
        (name, authority.strip_prefix(name)?)
    };
    if !suffix.is_empty() && !suffix.strip_prefix(':').is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u16>().is_ok_and(|v| v > 0)) {
        return None;
    }
    Some(name)
}

const INVALID: &str = "Copy a Netscape cookies file or a single Cookie header for this site.";
fn pair_ok(k: &str, v: &str) -> bool {
    !k.is_empty()
        && k.len() <= 1024
        && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        && v.len() <= 32 * 1024
        && !v.chars().any(char::is_control)
}
fn normalize(input: &str, link: &str) -> Result<Arc<str>, String> {
    let error = || i18n::t(INVALID).to_string();
    if input.len() > 1024 * 1024 {
        return Err(i18n::t("Pasted cookies exceed 1 MB. Select a file in Settings.").into());
    }
    let site = host(link)
        .filter(|s| !s.contains(':') && link.starts_with("https://"))
        .ok_or_else(|| i18n::t("Enter the HTTPS link before pasting cookies.").to_string())?
        .to_ascii_lowercase();
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    let mut count = 0usize;
    let input = input.trim_start_matches('\u{feff}').trim_matches(['\n', '\r', ' ']);
    if input.contains('\t') {
        // Keep only this site's entries. Preserve host-only scope, #HttpOnly_
        // and path, never widen a domain or turn a secure cookie into plain text.
        for (i, line) in input.lines().enumerate() {
            if i >= 8192 || line.len() > 65536 {
                return Err(error());
            }
            if line.is_empty() || (line.starts_with('#') && !line.starts_with("#HttpOnly_")) {
                continue;
            }
            let mut fields = line.split('\t');
            let domain = fields.next().ok_or_else(error)?.trim_start_matches("#HttpOnly_");
            let sub = fields.next().ok_or_else(error)?;
            let path = fields.next().ok_or_else(error)?;
            let secure = fields.next().ok_or_else(error)?;
            let expires = fields.next().ok_or_else(error)?;
            let key = fields.next().ok_or_else(error)?;
            let value = fields.next().ok_or_else(error)?;
            if fields.next().is_some()
                || !pair_ok(key, value)
                || !matches!(sub, "TRUE" | "FALSE")
                || domain.starts_with('.') != (sub == "TRUE")
                || !matches!(secure, "TRUE" | "FALSE")
                || !path.starts_with('/')
                || path.chars().any(char::is_control)
                || (!expires.is_empty() && expires.parse::<u64>().is_err())
            {
                return Err(error());
            }
            let bare = domain.strip_prefix('.').unwrap_or(domain).to_ascii_lowercase();
            if site != bare && !(sub == "TRUE" && bare.contains('.') && site.strip_suffix(&bare).is_some_and(|s| s.ends_with('.'))) {
                continue;
            }
            out.push_str(line);
            out.push('\n');
            count += 1;
        }
    } else {
        let header = input.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("cookie")).map_or(input, |(_, v)| v);
        for item in header.split(';') {
            if item.trim().is_empty() {
                continue;
            }
            let (key, value) = item.trim().split_once('=').ok_or_else(error)?;
            if !pair_ok(key, value) || count >= 256 || header.contains(['\n', '\r']) {
                return Err(error());
            }
            out.push_str(&format!("{site}\tFALSE\t/\tTRUE\t0\t{key}\t{value}\n"));
            count += 1;
        }
    }
    if count == 0 || out.len() > 2 * 1024 * 1024 {
        return Err(error());
    }
    Ok(out.into())
}

pub(super) fn paste(app: &mut FilmcraftApp) -> Result<(), String> {
    let link = app.downloader.url.trim();
    if !link.starts_with("https://") || host(link).is_none() {
        return Err(i18n::t("Enter the HTTPS link before pasting cookies.").into());
    }
    let text = app.hooks.clipboard_text.as_mut().and_then(|f| f()).ok_or_else(|| i18n::t(INVALID).to_string())?;
    let jar = normalize(&text, link)?;
    app.downloader.drop_check();
    app.downloader.access = Some(Access::Pasted(jar));
    app.downloader.status = i18n::t("Cookies ready for this link only.").into();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cookies_are_bound_to_one_url_and_never_appear_in_control_state() {
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.hooks.clipboard_text = Some(Box::new(|| Some("Cookie: a=private_test_value==; b=2".into())));
        app.downloader.change_link("https://video.example.org/watch".into());
        paste(&mut app).unwrap();
        let (_, jar) = app.downloader.request(DownloaderPrefs::default());
        assert!(jar.unwrap().contains("video.example.org\tFALSE\t/\tTRUE\t0\ta\tprivate_test_value==\n"));
        assert!(!app.downloader.inspect().to_string().contains("private_test_value"));
        assert!(!app.session.prefs.to_value().to_string().contains("private_test_value"));
        app.downloader.change_link("https://video.example.org/different".into());
        assert!(app.downloader.request(DownloaderPrefs::default()).1.is_none());
    }
    #[test]
    fn closing_downloader_discards_access_and_preview() {
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        app.show_panel(crate::dock::PanelKind::Downloader);
        app.downloader.change_link("https://video.example.org/watch".into());
        app.hooks.clipboard_text = Some(Box::new(|| Some("a=test".into())));
        paste(&mut app).unwrap();
        app.downloader.checked_url = app.downloader.url.clone();
        let ctx = egui::Context::default();
        super::super::tick(&mut app, &ctx);
        assert!(app.downloader.access.is_some());
        app.apply_dock(craft_ui::docking::Action::Close { panel: crate::dock::PanelKind::Downloader }).unwrap();
        super::super::tick(&mut app, &ctx);
        assert!(app.downloader.access.is_none() && app.downloader.checked_url.is_empty());
    }
    #[test]
    fn pasted_jar_is_filtered_and_bounded() {
        let url = "https://video.example.org:443/watch";
        let txt = "# Netscape HTTP Cookie File\r\n#HttpOnly_.example.org\tTRUE\t/\tTRUE\t0\tone\t123\r\nother.org\tFALSE\t/\tFALSE\t0\tother\t456\n.org\tTRUE\t/\tTRUE\t0\tany\t789\n";
        let jar = normalize(txt, url).unwrap();
        assert_eq!(jar.lines().count(), 2);
        assert!(jar.contains("#HttpOnly_.example.org"));
        for bad in ["", "a", "a=123\nOther: x", "a=123\0", "# Netscape HTTP Cookie File", "foo\tbar", "other.org\tFALSE\t/\tFALSE\t0\tother\t456"] {
            assert!(normalize(bad, url).is_err());
        }
        assert!(normalize("cookie=x", "http://example.org").is_err());
        assert!(normalize(&"a".repeat(1024 * 1024 + 1), url).is_err());
        for i in 0..txt.len() {
            let mut mutated = txt.as_bytes().to_vec();
            mutated[i] ^= 0x40;
            for x in [&mutated[..i], &mutated[..]] {
                assert!(std::panic::catch_unwind(|| normalize(&String::from_utf8_lossy(x), url)).is_ok());
            }
        }
    }
}
