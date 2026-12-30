//! Provider-specific endpoints, validation and response mapping. Results from
//! remote services (including restored favorites) never choose an arbitrary host.
use super::{Sound, Source, agent, l, valid_id};
use serde_json::Value;

const SMOTRI: &str = "https://smotri.cc/api/soundpad/smotri";
const AUDIO: &str = "https://smotri.cc/api/soundpad/audio/";
const RELAY: &str = "https://smotri.cc/api/soundpad/myinstants";
const MYINSTANTS: &str = "https://www.myinstants.com/api/v1/instants/";
const OPENVERSE: &str = "https://api.openverse.org/v1/audio/";

// Keep the full 100 characters for search text. The control panel prepends
// a category to Smotri requests only. A typed hashtag works on older clients.
pub(super) fn split_filter(query: &str) -> (Option<&str>, &str) {
    let Some(part) = query.strip_prefix('#') else { return (None, query) };
    let (name, rest) = part.split_once(' ').unwrap_or((part, ""));
    match name {
        "memes" | "voices" | "games" | "reactions" | "animals" | "alerts" | "impacts" | "transitions" | "foley" | "atmospheres" | "ru" | "us" | "uk"
        | "bank" | "originals" => (Some(name), rest.trim()),
        _ => (None, query),
    }
}

fn text(v: &Value, limit: usize) -> Option<String> {
    let s: String = v.as_str()?.trim().chars().filter(|c| !c.is_control()).take(limit).collect();
    (!s.is_empty()).then_some(s)
}

fn uuid(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}

pub(super) fn remote_extension(s: &Sound) -> Option<&'static str> {
    if !valid_id(&s.id) || s.url.len() > 2048 {
        return None;
    }
    match s.source {
        Source::Smotri if s.id.len() == 64 && s.id.bytes().all(|b| b.is_ascii_hexdigit()) => {
            let ext = s.url.strip_prefix(AUDIO)?.strip_prefix(&s.id)?.strip_prefix('.')?;
            ["wav", "mp3", "m4a"].into_iter().find(|e| *e == ext)
        }
        Source::MyInstants if super::trusted(&s.url) => Some("mp3"),
        Source::Openverse if uuid(&s.id) => {
            let (dir, file) = s.url.strip_prefix("https://cdn.freesound.org/previews/")?.split_once('/')?;
            let stem = file.strip_suffix(".mp3")?;
            (!dir.is_empty() && dir.bytes().all(|b| b.is_ascii_digit()) && valid_id(stem)).then_some("mp3")
        }
        _ => None,
    }
}

fn sound(row: &Value, source: Source) -> Option<Sound> {
    let (id, title, url, credit) = match source {
        Source::Smotri => (row["id"].as_str()?, text(&row["title"], 200)?, row["url"].as_str()?, text(&row["credit"], 160)?),
        Source::Openverse => {
            if row["license"] != "cc0" || row["source"] != "freesound" || row["mature"] == true || row["filetype"] != "mp3" {
                return None;
            }
            let creator = text(&row["creator"], 120).unwrap_or_else(|| "Freesound".into());
            (row["id"].as_str()?, text(&row["title"], 200)?, row["url"].as_str()?, format!("{creator} · CC0 · MP3"))
        }
        Source::MyInstants => {
            let slug = row["slug"].as_str().filter(|s| valid_id(s))?;
            let author = [&row["credit"], &row["user"]["username"], &row["user"], &row["username"], &row["author"]]
                .into_iter()
                .find_map(|v| text(v, 128))
                .unwrap_or_else(|| "MyInstants".into());
            (slug, text(&row["name"], 200).unwrap_or_else(|| slug.into()), row["sound"].as_str()?, author)
        }
        _ => return None,
    };
    if !valid_id(id) || url.len() > 2048 {
        return None;
    }
    let s = Sound { source, id: id.into(), title, url: url.into(), credit };
    remote_extension(&s)?;
    Some(s)
}

pub(super) fn parse(bytes: &[u8], source: Source, page: u32) -> Result<(Vec<Sound>, bool), String> {
    let err = l("Не удалось прочитать ответ каталога.", "Invalid sound catalog response.");
    let v: Value = serde_json::from_slice(bytes).map_err(|_| err)?;
    let rows = v["results"].as_array().ok_or(err)?;
    let next = match source {
        Source::Smotri => v["next"].as_bool().ok_or(err)?,
        Source::MyInstants => v["next"].as_str().is_some_and(|s| !s.is_empty()),
        Source::Openverse => v["page_count"].as_u64().is_some_and(|n| n > u64::from(page)),
        _ => return Err(err.into()),
    };
    Ok((rows.iter().take(50).filter_map(|row| sound(row, source)).collect(), next))
}

pub(super) fn error(e: ureq::Error, source: Source) -> String {
    let name = match source {
        Source::Smotri => "Smotri Sounds",
        Source::Openverse => "Openverse",
        Source::MyInstants => "MyInstants",
        _ => "SoundPad",
    };
    let message = match e {
        ureq::Error::StatusCode(401 | 403) if source == Source::MyInstants => {
            l("Проверьте токен в настройках SoundPad.", "Check the token in SoundPad settings.")
        }
        ureq::Error::StatusCode(503) if source == Source::MyInstants => l(
            "Общий доступ пока не подключён. Введите свой токен или откройте поиск на сайте.",
            "Shared access is not configured. Enter your own token or search on the website.",
        ),
        ureq::Error::StatusCode(429) => l("Достигнут лимит запросов. Повторите позже.", "Rate limit reached. Try again later."),
        ureq::Error::StatusCode(c) => return format!("{name}: HTTP {c}"),
        _ => l("Не удалось подключиться. Проверьте сеть.", "Connection failed. Check your network."),
    };
    format!("{name}: {message}")
}

pub(super) fn search(source: Source, query: &str, page: u32, key: &str) -> Result<(Vec<Sound>, bool), String> {
    let agent = agent();
    let req = match source {
        Source::Smotri => {
            let (category, text) = split_filter(query);
            let request = agent.get(SMOTRI).query("name", text);
            if let Some(name) = category { request.query("category", name) } else { request }
        }
        Source::MyInstants if key.is_empty() => agent.get(RELAY).query("name", query),
        Source::MyInstants => agent.get(MYINSTANTS).query("name", query).query("format", "json").header("Authorization", format!("Token {key}")),
        Source::Openverse => agent
            .get(OPENVERSE)
            .query("q", query)
            .query("license", "cc0")
            .query("source", "freesound")
            .query("extension", "mp3")
            .query("page_size", "20")
            .header("User-Agent", "Smotri SoundPad (https://smotri.cc)"),
        _ => return Err("Offline source".into()),
    };
    let mut res = req.query("page", page.to_string()).call().map_err(|e| error(e, source))?;
    let bytes = res
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_vec()
        .map_err(|_| l("Ошибка загрузки каталога или ответ больше 1 МБ.", "Catalog download failed or exceeded 1 MB."))?;
    parse(&bytes, source, page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn category_is_separate_from_the_public_search_term() {
        assert_eq!(split_filter("#games смех кота"), (Some("games"), "смех кота"));
        assert_eq!(split_filter("#animals"), (Some("animals"), ""));
        assert_eq!(split_filter("#Pencil ALL"), (None, "#Pencil ALL"));
        assert_eq!(split_filter("#games&url=x t"), (None, "#games&url=x t"));
    }

    #[test]
    fn cc0_only_recognized_preview_cdn_and_pagination() {
        let mut row = json!({"id":"3ea88ccb-48e7-4ed7-b226-f8ec6ea8e28d","creator":"Author","title":"Knock","source":"freesound","filetype":"mp3","license":"cc0","url":"https://cdn.freesound.org/previews/173/173941_3229685-hq.mp3"});
        let data = json!({"results":[row],"page_count":2}).to_string();
        let (rows, next) = parse(data.as_bytes(), Source::Openverse, 1).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(next);
        assert!(rows[0].credit.contains("Author"));
        assert!(!parse(data.as_bytes(), Source::Openverse, 2).unwrap().1);
        for (field, val) in [
            ("url", "https://cdn.freesound.org.evil/previews/1/x.mp3"),
            ("url", "https://cdn.freesound.org/previews/1/../../x.mp3"),
            ("license", "by-nc"),
            ("id", "../bad"),
        ] {
            let mut r = row.clone();
            r[field] = json!(val);
            assert!(sound(&r, Source::Openverse).is_none());
        }
        row["mature"] = json!(true);
        assert!(sound(&row, Source::Openverse).is_none());
    }
    #[test]
    fn smotri_hash_and_path_bound_to_each_other() {
        let hash = "a".repeat(64);
        let mut row = json!({"id":hash,"title":"UI / Tap","credit":"Original","url":format!("{AUDIO}{hash}.wav")});
        let data = json!({"results":[row],"next":true}).to_string();
        let (rows, next) = parse(data.as_bytes(), Source::Smotri, 1).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(next);
        assert!(remote_extension(&rows[0]).is_some());
        for v in [format!("{AUDIO}{}.wav", "b".repeat(64)), format!("{AUDIO}{hash}.wav?url=test"), format!("{AUDIO}{hash}.exe")] {
            row["url"] = json!(v);
            assert!(sound(&row, Source::Smotri).is_none());
        }
        for i in 0..data.len() {
            let bytes = data.as_bytes().get(..i).unwrap();
            assert!(std::panic::catch_unwind(|| parse(bytes, Source::Smotri, 1)).unwrap().is_err());
            let mut mutated = data.as_bytes().to_vec();
            mutated[i] ^= 0x40;
            assert!(std::panic::catch_unwind(|| parse(&mutated, Source::Smotri, 1)).is_ok());
        }
    }
}
