//! Bounded voice grammar for docked media workflows. Ordinals refer to visible result order.
use super::grammar::{Intent, number};
use serde_json::json;
// A spoken request to clean selected audio opens analysis for review. Never
// implicitly accept proposed edits or widen an unspecified scope to all tracks.
fn cleanup(s: &str) -> Option<Intent> {
    let (verb, rest) = s.split_once(' ')?;
    if !matches!(
        verb,
        "удали"
            | "удалить"
            | "убери"
            | "убрать"
            | "вырежи"
            | "вырежь"
            | "вырезать"
            | "срежь"
            | "почисти"
            | "найди"
            | "проанализируй"
            | "delete"
            | "remove"
            | "trim"
            | "cut"
            | "find"
            | "analyze"
    ) {
        return None;
    }
    let body = rest.strip_prefix("out ").filter(|_| verb == "cut").unwrap_or(rest);
    let mut parts = body.split_whitespace();
    let mut kind = None;
    let mut count = 0;
    while let Some(w) = parts.next() {
        let next = match w {
            "из" | "с" | "в" | "на" | "from" | "in" | "on" => break,
            "все" | "всю" | "лишнюю" | "лишние" | "ненужные" | "повторные" | "повторяющиеся" | "длинные" | "the" | "all" | "extra" | "unwanted" =>
            {
                continue;
            }
            "тишину" | "тишина" | "паузы" | "silence" | "silences" | "pauses" => false,
            "дубли" | "дубликаты" | "повторы" | "duplicates" | "retakes" => true,
            "silent" if matches!(parts.next(), Some("gaps" | "sections")) => false,
            "duplicate" | "repeated" if parts.next() == Some("takes") => true,
            _ => return None,
        };
        kind = Some(next);
        count += 1;
    }
    if count != 1 {
        return None;
    }
    let suffix = parts.collect::<Vec<_>>().join(" ");
    let last = body.split_whitespace().last()?;
    if suffix.is_empty() && matches!(last, "из" | "с" | "в" | "на" | "from" | "in" | "on") {
        return None;
    }
    if !suffix.is_empty() {
        let src = suffix.strip_prefix("the ").unwrap_or(&suffix);
        if !matches!(
            src,
            "клипа"
                | "клипов"
                | "клипе"
                | "клипах"
                | "этом клипе"
                | "этого клипа"
                | "этих клипов"
                | "выделения"
                | "выделенном"
                | "выделенном клипе"
                | "выделенных клипах"
                | "выделенного клипа"
                | "выделенных клипов"
                | "выбранного клипа"
                | "выбранных клипов"
                | "выбранном клипе"
                | "выбранных клипах"
                | "clip"
                | "clips"
                | "this clip"
                | "these clips"
                | "selected clip"
                | "selected clips"
                | "selection"
        ) {
            return None;
        }
    }
    Some(Intent { id: if kind? { "jarvis.cleanupDuplicates" } else { "jarvis.cleanupSilence" }, params: json!({}) })
}

pub(super) fn parse(s: &str) -> Option<Intent> {
    if let Some(i) = cleanup(s) {
        return Some(i);
    }
    for (phrases, param, value) in [
        (&["включи хит режим", "shaker hit mode on"][..], "hit_mode", json!(true)),
        (&["выключи хит режим", "непрерывная тряска", "shaker hit mode off"][..], "hit_mode", json!(false)),
        (&["пресет шейкера ударный", "shaker preset hit"][..], "preset", json!(0)),
        (&["пресет шейкера эдит", "пресет шейкера edit", "shaker preset edit", "пресет шейкера эдт", "shaker preset edt"][..], "preset", json!(1)),
        (&["пресет шейкера с рук", "shaker preset handheld"][..], "preset", json!(2)),
    ] {
        if phrases.contains(&s) {
            return Some(Intent { id: "voice.parameter", params: json!({"effect":"shaker","param":param,"value":value}) });
        }
    }
    if let Some(rest) = s.strip_prefix("скачай качество ").or_else(|| s.strip_prefix("download quality ")) {
        let n = number(rest).filter(|n| [144, 240, 360, 480, 720, 1080, 1440, 2160, 4320].contains(n))?;
        return Some(Intent { id: "downloader.download", params: json!({"quality":n.to_string()}) });
    }
    if matches!(s, "скачай только аудио" | "download audio only") {
        return Some(Intent { id: "downloader.download", params: json!({"quality":"audio"}) });
    }
    for (prefix, id) in [
        ("оставь дубль ", "jarvis.keepTake"),
        ("keep take ", "jarvis.keepTake"),
        ("прослушай дубль ", "jarvis.previewTake"),
        ("preview take ", "jarvis.previewTake"),
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            let (take, group) = rest.split_once(" в группе ").or_else(|| rest.split_once(" in group "))?;
            let take = ordinal(take).filter(|n| (1..=100).contains(n))?;
            let group = ordinal(group).filter(|n| (1..=100).contains(n))?;
            return Some(Intent { id, params: json!({"group":group-1,"keep":take-1,"take":take-1}) });
        }
    }
    if let Some(rest) = s.strip_prefix("выбери секвенцию для шортсов ").or_else(|| s.strip_prefix("shorts source sequence ")) {
        let n = ordinal(rest).filter(|n| (1..=100).contains(n))?;
        return Some(Intent { id: "jarvis.shortsSource", params: json!({"index":n}) });
    }
    let library = match s {
        "открой смотри саундс" | "звуки смотри" | "open smotri sounds" => Some("smotri"),
        "открой мои звуки" | "мои звуки" | "open my sounds" => Some("local"),
        "открой избранные звуки" | "избранные звуки" | "open favorite sounds" => Some("favorites"),
        "открой май инстантс" | "открой myinstants" | "open myinstants" | "open my instants" => Some("myinstants"),
        "открой опенверс" | "открой openverse" | "open openverse" | "open open verse" => Some("openverse"),
        _ => None,
    };
    if let Some(source) = library {
        return Some(Intent { id: "soundpad.source", params: json!({"source":source}) });
    }
    for (prefix, enabled) in [("в избранное звук ", true), ("убери из избранного звук ", false), ("favorite sound ", true), ("unfavorite sound ", false)]
    {
        if let Some(rest) = s.strip_prefix(prefix) {
            let n = ordinal(rest).filter(|n| (1..=50).contains(n))?;
            return Some(Intent { id: "soundpad.favorite", params: json!({"index":n,"enabled":enabled}) });
        }
    }
    if let Some(rest) = s.strip_prefix("добавь звук ").and_then(|s| s.strip_suffix(" в избранное")) {
        let n = ordinal(rest).filter(|n| (1..=50).contains(n))?;
        return Some(Intent { id: "soundpad.favorite", params: json!({"index":n,"enabled":true}) });
    }
    for (prefix, id) in [
        ("найди звук ", "soundpad.search"),
        ("найти звук ", "soundpad.search"),
        ("поищи звуки ", "soundpad.search"),
        ("найди саунд ", "soundpad.search"),
        ("найди саунд эффект ", "soundpad.search"),
        ("найди звуки ", "soundpad.search"),
        ("поищи звук ", "soundpad.search"),
        ("поиск звука ", "soundpad.search"),
        ("найди в саундпаде ", "soundpad.search"),
        ("find sound ", "soundpad.search"),
        ("search sounds ", "soundpad.search"),
        ("search soundpad for ", "soundpad.search"),
        ("найди гифку ", "inserts.search"),
        ("поищи гифку ", "inserts.search"),
        ("найди вставку ", "inserts.search"),
        ("find gif ", "inserts.search"),
        ("search gifs ", "inserts.search"),
    ] {
        if let Some(q) = s.strip_prefix(prefix).filter(|q| !q.is_empty() && q.chars().count() <= 50) {
            return Some(Intent { id, params: json!({"query":q}) });
        }
    }
    for (prefix, id) in [
        ("послушай звук ", "soundpad.preview"),
        ("прослушай звук ", "soundpad.preview"),
        ("включи звук номер ", "soundpad.preview"),
        ("проиграй звук ", "soundpad.preview"),
        ("play sound ", "soundpad.preview"),
        ("preview sound ", "soundpad.preview"),
        ("добавь звук ", "soundpad.import"),
        ("импортируй звук ", "soundpad.import"),
        ("вставь звук ", "soundpad.import"),
        ("add sound ", "soundpad.import"),
        ("import sound ", "soundpad.import"),
        ("добавь гифку ", "jarvis.importGif"),
        ("import gif ", "jarvis.importGif"),
        ("выбери шортс ", "jarvis.shortsSelect"),
        ("выдели фрагмент ", "jarvis.shortsSelect"),
        ("select short ", "jarvis.shortsSelect"),
        ("покажи шортс ", "jarvis.shortsPreview"),
        ("просмотри фрагмент ", "jarvis.shortsPreview"),
        ("preview short ", "jarvis.shortsPreview"),
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            let (rest, timeline) = if let Some(r) = rest.strip_suffix(" в проект").or_else(|| rest.strip_suffix(" into project")) {
                (r, Some(false))
            } else if let Some(r) = rest.strip_suffix(" на таймлайн").or_else(|| rest.strip_suffix(" to timeline")) {
                (r, Some(true))
            } else {
                (rest, None)
            };
            let rest = rest.strip_prefix("номер ").or_else(|| rest.strip_prefix("number ")).unwrap_or(rest);
            let n = ordinal(rest).filter(|n| (1..=50).contains(n))?;
            let mut p = json!({"index":n});
            if let Some(v) = timeline {
                p["timeline"] = json!(v);
            }
            return Some(Intent { id, params: p });
        }
    }
    match s {
        "проанализируй выделенный клип" | "шортсы из выделения" | "analyze selection for shorts" => {
            return Some(Intent { id: "jarvis.shortsAnalyze", params: json!({"scope":"selection"}) });
        }
        "проанализируй текущую секвенцию" | "шортсы из текущей секвенции" | "analyze current sequence for shorts" =>
        {
            return Some(Intent { id: "jarvis.shortsAnalyze", params: json!({"scope":"active"}) });
        }
        "три компоновки шортсов" | "three shorts layouts" => {
            return Some(Intent { id: "jarvis.shortsOptions", params: json!({"layouts":["cameraTop","cameraBottom","pip"]}) });
        }
        _ => {}
    }
    for prefix in ["проанализируй шортсы на ", "найди фрагменты на ", "анализ шортсов на ", "analyze shorts for "]
    {
        if let Some(rest) = s.strip_prefix(prefix) {
            let n = number(rest.strip_suffix(" секунд").or_else(|| rest.strip_suffix(" seconds")).unwrap_or(rest)).filter(|n| [30, 60, 90].contains(n))?;
            return Some(Intent { id: "jarvis.shortsAnalyze", params: json!({"duration":n}) });
        }
    }
    if matches!(s, "выключи субтитры шортсов" | "shorts captions off") {
        return Some(Intent { id: "jarvis.shortsOptions", params: json!({"captions":false}) });
    }
    if matches!(s, "включи субтитры шортсов" | "shorts captions on") {
        return Some(Intent { id: "jarvis.shortsOptions", params: json!({"captions":true}) });
    }
    for prefix in ["сделай версии шортсов ", "вариации шортсов ", "shorts versions "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            let n = number(rest).filter(|n| (1..=5).contains(n))?;
            return Some(Intent { id: "jarvis.shortsOptions", params: json!({"versions":n}) });
        }
    }
    for (phrases, key, value) in [
        (&["субтитры шортсов анимация поп", "shorts captions pop"][..], "animation", "pop"),
        (&["субтитры шортсов плавное появление", "shorts captions fade"][..], "animation", "fade"),
        (&["субтитры шортсов без анимации", "shorts captions no animation"][..], "animation", "none"),
        (&["субтитры шортсов минимальные", "shorts captions minimal"][..], "captionPreset", "minimal"),
        (&["субтитры шортсов с подложкой", "shorts captions boxed"][..], "captionPreset", "boxed"),
        (&["субтитры шортсов акцент", "shorts captions accent"][..], "captionPreset", "accent"),
        (&["шортсы с размытым фоном", "shorts blurred background"][..], "layout", "background"),
        (&["шортсы вебка сверху", "вебка сверху", "шортсы камера сверху", "shorts camera top"][..], "layout", "cameraTop"),
        (&["шортсы вебка снизу", "вебка снизу", "шортсы камера снизу", "shorts camera bottom"][..], "layout", "cameraBottom"),
        (&["шортсы сплит скрин", "шортсы разделенный экран", "shorts split screen"][..], "layout", "split"),
        (&["шортсы автокадрирование", "shorts auto framing"][..], "layout", "auto"),
        (&["шортсы заполнить кадр", "shorts fill frame"][..], "layout", "fill"),
        (&["субтитры шортсов сверху", "shorts captions top"][..], "position", "top"),
        (&["субтитры шортсов снизу", "shorts captions bottom"][..], "position", "bottom"),
        (&["субтитры шортсов по центру", "shorts captions center"][..], "position", "center"),
        (&["вертикальный формат шортсов", "shorts portrait format"][..], "format", "9:16"),
        (&["квадратный формат шортсов", "shorts square format"][..], "format", "1:1"),
    ] {
        if phrases.contains(&s) {
            return Some(Intent { id: "jarvis.shortsOptions", params: json!({key:value}) });
        }
    }
    None
}
/// Spoken ordinals, inflected Russian forms, and transcribed suffixes such as "23rd" or "23 й".
/// Never concatenate unrelated numbers or accept an arbitrary suffix on a digit.
pub(super) fn ordinal(s: &str) -> Option<i64> {
    fn unit(s: &str) -> Option<i64> {
        if let Some(n) = number(s) {
            return Some(n);
        }
        if s.starts_with(|c: char| c.is_ascii_digit()) {
            let digits = s.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let n = digits.parse::<i64>().ok()?;
            let suffix = match (n % 100, n % 10) {
                (11..=13, _) => "th",
                (_, 1) => "st",
                (_, 2) => "nd",
                (_, 3) => "rd",
                _ => "th",
            };
            return (s.strip_prefix(digits) == Some(suffix)).then_some(n);
        }
        let stems = [
            ("перв", "first", 1),
            ("втор", "second", 2),
            ("трет", "third", 3),
            ("четверт", "fourth", 4),
            ("пят", "fifth", 5),
            ("шест", "sixth", 6),
            ("седьм", "seventh", 7),
            ("восьм", "eighth", 8),
            ("девят", "ninth", 9),
            ("десят", "tenth", 10),
            ("одиннадцат", "eleventh", 11),
            ("двенадцат", "twelfth", 12),
            ("тринадцат", "thirteenth", 13),
            ("четырнадцат", "fourteenth", 14),
            ("пятнадцат", "fifteenth", 15),
            ("шестнадцат", "sixteenth", 16),
            ("семнадцат", "seventeenth", 17),
            ("восемнадцат", "eighteenth", 18),
            ("девятнадцат", "nineteenth", 19),
            ("двадцат", "twentieth", 20),
            ("тридцат", "thirtieth", 30),
            ("сороков", "fortieth", 40),
            ("пятидесят", "fiftieth", 50),
            ("шестидесят", "sixtieth", 60),
            ("семидесят", "seventieth", 70),
            ("восьмидесят", "eightieth", 80),
            ("девяност", "ninetieth", 90),
            ("сот", "hundredth", 100),
        ];
        stems.into_iter().find_map(|(ru, en, n)| {
            let inflected = s.strip_prefix(ru).is_some_and(|tail| {
                if n == 3 {
                    matches!(tail, "ий" | "ьего" | "ьему" | "ьем" | "ьим" | "ья" | "ью" | "ьей" | "ье")
                } else {
                    matches!(tail, "ый" | "ой" | "ое" | "ую" | "ая" | "ого" | "ому" | "ом" | "ым")
                }
            });
            (s == en || inflected).then_some(n)
        })
    }
    let n = if let Some((a, b)) = s.split_once(' ') {
        if matches!(b, "й" | "м" | "го" | "му" | "ую" | "е" | "ая" | "ой" | "ом" | "ым") {
            a.parse::<i64>().ok()?
        } else {
            let tens = number(a)?;
            let units = unit(b)?;
            if !(20..=90).contains(&tens) || tens % 10 != 0 || !(1..=9).contains(&units) || a.chars().any(|c| c.is_ascii_digit()) {
                return None;
            }
            tens.checked_add(units)?
        }
    } else {
        unit(s)?
    };
    (1..=10000).contains(&n).then_some(n)
}
pub(super) fn execute(app: &mut crate::FilmcraftApp, id: &str, p: &serde_json::Value) -> Result<serde_json::Value, String> {
    use serde_json::Value;
    match id {
        "jarvis.keepTake" | "jarvis.previewTake" => {
            let mut params = p.clone();
            crate::panels::audio_cleanup::review_params(app, &mut params)?;
            if id == "jarvis.keepTake" {
                app.stop();
                app.session.execute("audioCleanup.apply", params).map_err(|e| e.to_string())
            } else {
                crate::panels::audio_cleanup::preview_command(app, &params)
            }
        }
        "jarvis.soundNext" | "jarvis.soundPrevious" => {
            let state = app.soundpad.inspect();
            let page = state["page"].as_u64().unwrap_or(1);
            let page = if id == "jarvis.soundNext" {
                if state["next"] != true {
                    return Err("No next page".into());
                }
                page.saturating_add(1)
            } else {
                page.saturating_sub(1).max(1)
            };
            crate::soundpad::command(app, "soundpad.search", json!({"query":state["searched"],"page":page}))
        }
        "jarvis.shortsSource" => {
            let i = index(p)?;
            let seq = app.session.project.sequences().nth(i).ok_or("Sequence number out of range")?.id;
            app.shorts.source = Some(seq);
            app.shorts.scope = "sequence".into();
            app.shorts.page = "analysis".into();
            app.shorts.selected.clear();
            Ok(Value::Null)
        }
        "jarvis.shortsFolder" => {
            app.pick_ui(crate::native_dialogs::FileDialog::Folder { at: None }, |app, paths| {
                if let Some(p) = paths.into_iter().next() {
                    app.shorts.folder = p;
                }
            });
            Ok(Value::Null)
        }
        "jarvis.importGif" => {
            let i = index(p)?;
            let state = app.inserts.inspect();
            let id = state["results"].as_array().and_then(|r| r.get(i)).and_then(|r| r["id"].as_str()).ok_or("Choose a GIF from search results")?;
            crate::inserts::command(app, "inserts.import", json!({"id":id}))
        }
        "jarvis.shortsAnalyze" => {
            if let Some(duration) = p.get("duration") {
                let secs = duration.as_u64().filter(|n| matches!(n, 30 | 60 | 90)).ok_or("Expected 30, 60 or 90 seconds")?;
                app.shorts.duration = secs as u32;
            }
            if let Some(scope) = p.get("scope") {
                app.shorts.scope = scope.as_str().filter(|k| matches!(*k, "selection" | "active" | "sequence")).ok_or("Invalid scope")?.to_owned();
            }
            let mut d = std::mem::take(&mut app.shorts);
            let result = crate::shorts::start_analysis(app, &mut d);
            app.shorts = d;
            app.show_panel(crate::dock::PanelKind::VerticalVideos);
            result
        }
        "jarvis.shortsSelect" | "jarvis.shortsSelectAll" | "jarvis.shortsPreview" => {
            let status = app.session.execute("shorts.status", json!({})).map_err(|e| e.to_string())?;
            if status["valid"] != true {
                return Err("Analyze the source sequence first".into());
            }
            let rows = status["proposals"].as_array().ok_or("No proposals")?;
            app.shorts.page = "review".into();
            if id == "jarvis.shortsSelectAll" {
                app.shorts.selected = (0..rows.len()).collect();
                return Ok(Value::Null);
            }
            let i = index(p)?;
            rows.get(i).ok_or("Short number out of range")?;
            if id == "jarvis.shortsSelect" {
                app.shorts.selected.insert(i);
            } else {
                let mut d = std::mem::take(&mut app.shorts);
                let result = crate::shorts::preview(app, &mut d, &status, i);
                app.shorts = d;
                result?;
            }
            Ok(Value::Null)
        }
        "jarvis.shortsCreate" => {
            let v = app.session.execute("shorts.create", json!({"selected":app.shorts.selected,"options":app.shorts.options})).map_err(|e| e.to_string())?;
            for id in v["sequences"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(filmcraft_project::ItemId) {
                app.shorts.created.push(id);
                app.shorts.export_selected.insert(id);
            }
            app.shorts.page = "export".into();
            Ok(v)
        }
        "jarvis.shortsExport" => {
            app.session.execute("shorts.export", json!({"sequences":app.shorts.export_selected,"folder":app.shorts.folder})).map_err(|e| e.to_string())
        }
        "jarvis.shortsOptions" => {
            let mut v = serde_json::to_value(&app.shorts.options).map_err(|e| e.to_string())?;
            for (k, x) in p.as_object().ok_or("Invalid options")? {
                v[k] = x.clone();
            }
            if p.get("layout").is_some() && p.get("layouts").is_none() {
                v["layouts"] = json!([]);
            }
            let options: filmcraft_engine::shorts::Options = serde_json::from_value(v).map_err(|e| e.to_string())?;
            options.validate().map_err(|e| e.to_string())?;
            app.shorts.options = options;
            app.shorts.page = "design".into();
            Ok(Value::Null)
        }
        "jarvis.cleanupSilence" | "jarvis.cleanupDuplicates" => {
            let duplicates = id == "jarvis.cleanupDuplicates";
            crate::panels::audio_cleanup::open(app, duplicates)?;
            app.session.execute("audioCleanup.analyze", json!({"duplicates":duplicates,"autoThreshold":true})).map_err(|e| e.to_string())
        }
        _ => Err("Unknown workflow voice command".into()),
    }
}
fn index(p: &serde_json::Value) -> Result<usize, String> {
    p["index"].as_u64().and_then(|n| usize::try_from(n).ok()).and_then(|n| n.checked_sub(1)).ok_or_else(|| "Result number required".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workflow_variants_are_bounded() {
        for (s, id) in [
            ("найди звук удар", "soundpad.search"),
            ("открой мои звуки", "soundpad.source"),
            ("open favorite sounds", "soundpad.source"),
            ("добавь звук второй в избранное", "soundpad.favorite"),
            ("unfavorite sound 1", "soundpad.favorite"),
            ("play sound second", "soundpad.preview"),
            ("добавь звук три на таймлайн", "soundpad.import"),
            ("выбери шортс второй", "jarvis.shortsSelect"),
            ("проанализируй шортсы на шестьдесят секунд", "jarvis.shortsAnalyze"),
            ("найди гифку кот", "inserts.search"),
        ] {
            assert_eq!(parse(s).unwrap().id, id, "{s}");
        }
        for s in [
            "добавь звук 0",
            "добавь звук 9999999999999999999999",
            "play sound second and delete everything",
            "проанализируй шортсы на 999 секунд",
            "сделай версии шортсов 0",
        ] {
            assert!(parse(s).is_none(), "{s}");
        }
    }
}
