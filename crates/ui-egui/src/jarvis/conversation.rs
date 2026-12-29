//! Conservative conversational rewriting, followed by the existing typed command grammar.
//! Never discard an unknown clause or execute a recognized prefix of a longer request.
use super::{Intent, json, natural, normalize, parse_single};

fn trim_intro(mut s: &str) -> &str {
    for _ in 0..4 {
        let next = [
            "я хочу чтобы ты ",
            "нужно ",
            "надо ",
            "давай сначала ",
            "сначала ",
            "там ",
            "теперь ",
            "first of all ",
            "now ",
            "я хочу ",
            "хочу ",
            "можешь пожалуйста ",
            "можешь ",
            "давай ",
            "пожалуйста ",
            "could you please ",
            "could you ",
            "can you ",
            "i want you to ",
            "please ",
        ]
        .iter()
        .find_map(|p| s.strip_prefix(p));
        match next {
            Some(next) => s = next,
            None => break,
        }
    }
    s.trim()
}
fn clause(text: &str) -> Option<Intent> {
    if let Some(i) = parse_single(text) {
        return Some(i);
    }
    let n = normalize(text);
    let s = trim_intro(&n);
    if s != n
        && let Some(i) = parse_single(s)
    {
        return Some(i);
    }
    // A destructive request must have matched a complete target above. Never
    // "repair" conflicting pronouns by stripping them and retrying deletion.
    if s.split_whitespace()
        .next()
        .is_some_and(|w| matches!(w, "удали" | "удалить" | "убери" | "убрать" | "сотри" | "стереть" | "delete" | "remove" | "clear" | "ripple"))
    {
        return None;
    }
    // Keep named clips opaque: e.g. a title containing “then” is not a command separator.
    if s.contains("по имени ") || s.contains("named ") {
        return parse_single(s);
    }
    let mut body = s.to_string();
    let mut target = None;
    // Extract a target before the verb, or following a complete action.
    if let Some(rest) = s.strip_prefix("на ").or_else(|| s.strip_prefix("on ")) {
        for verb in [
            " сделать ",
            " уменьшить ",
            " увеличить ",
            " добавить ",
            " разрезать ",
            " сделай ",
            " уменьши ",
            " увеличь ",
            " понизь ",
            " повысь ",
            " добавь ",
            " накинь ",
            " наложи ",
            " примени ",
            " установи ",
            " поставь ",
            " разрежь ",
            " reduce ",
            " decrease ",
            " increase ",
            " add ",
            " split ",
            " set ",
        ] {
            if let Some((t, action)) = rest.split_once(verb) {
                target = Some(natural::target(t)?);
                body = format!("{} {}", verb.trim(), action);
                break;
            }
        }
    } else {
        for sep in [" на ", " on "] {
            if let Some((action, t)) = s.rsplit_once(sep)
                && (t.contains("клип") || t.contains("clip"))
            {
                target = Some(natural::target(t)?);
                body = action.into();
                break;
            }
        }
    }
    let mut words: Vec<&str> = body.split_whitespace().collect();
    // Pronouns refer to the current selection (including a preceding select step).
    words.retain(|w| !matches!(*w, "его" | "ее" | "ему" | "it"));
    if let Some(first) = words.first_mut() {
        let verbs = ["уменьши", "увеличь", "понизь", "повысь", "выдели", "разрежь", "добавь", "decrease", "increase", "select"];
        if !verbs.contains(first) {
            let matches: Vec<_> = verbs.into_iter().filter(|v| super::near_phrase(first, v)).collect();
            if matches.len() == 1 {
                *first = matches[0];
            }
        }
    }
    let mut body = words.join(" ");
    for (a, b) in [
        ("сделать ", "сделай "),
        ("уменьшить ", "уменьши "),
        ("увеличить ", "увеличь "),
        ("выделить ", "выдели "),
        ("добавить ", "добавь "),
        ("понизить ", "понизь "),
        ("reduce ", "decrease "),
        ("lower ", "decrease "),
        ("raise ", "increase "),
    ] {
        if let Some(rest) = body.strip_prefix(a) {
            body = format!("{b}{rest}");
            break;
        }
    }
    for (property, alias) in [("яркость", "яркость"), ("масштаб", "масштаб"), ("размер", "размер"), ("непрозрачность", "непрозрачность")]
    {
        for (word, verb) in [
            ("поменьше", "уменьши"),
            ("меньше", "уменьши"),
            ("пониже", "уменьши"),
            ("ниже", "уменьши"),
            ("побольше", "увеличь"),
            ("больше", "увеличь"),
            ("повыше", "увеличь"),
            ("выше", "увеличь"),
        ] {
            let form = format!("сделай {property} {word}");
            if let Some(tail) = body.strip_prefix(&form) {
                if tail.is_empty() {
                    return None;
                } // No silent “a little” numeric defaults.
                body = format!("{verb} {alias}{tail}");
                break;
            }
        }
    }
    let half = matches!(
        body.as_str(),
        "разрежь пополам"
            | "разрежь клип пополам"
            | "раздели пополам"
            | "раздели клип пополам"
            | "обрежь пополам"
            | "обрезать пополам"
            | "разрезать пополам"
            | "разделить пополам"
            | "split in half"
            | "split clip in half"
            | "split the clip in half"
            | "cut in half"
    );
    let mut intent = if half { Intent::new("voice.splitHalf", json!({})) } else { parse_single(&body)? };
    if let Some(t) = target {
        if !matches!(intent.id, "voice.parameter" | "voice.effect" | "voice.shake" | "voice.splitHalf" | "voice.duration" | "voice.reorder" | "jarvis.askShake")
        {
            return None;
        }
        intent.params["target"] = t;
    }
    Some(intent)
}
// A VAD pause need not produce punctuation. Split at a second verb only when
// the preceding words already form a complete command (not "on clip 2 ...").
fn action(word: &str) -> bool {
    matches!(
        word,
        "выдели"
            | "выделить"
            | "выбери"
            | "выбрать"
            | "удали"
            | "удалить"
            | "убери"
            | "убрать"
            | "сотри"
            | "стереть"
            | "подвинь"
            | "подвинуть"
            | "перемести"
            | "переместить"
            | "передвинь"
            | "передвинуть"
            | "поставь"
            | "поставить"
            | "переставь"
            | "переставить"
            | "помести"
            | "поместить"
            | "перенеси"
            | "перенести"
            | "сдвинуть"
            | "сдвинь"
            | "перейди"
            | "перейти"
            | "сдвинься"
            | "сдвинуться"
            | "переместись"
            | "переместиться"
            | "прыгни"
            | "разрежь"
            | "раздели"
            | "разделить"
            | "разрезать"
            | "сделай"
            | "сделать"
            | "сократи"
            | "обрежь"
            | "уменьши"
            | "уменьшить"
            | "увеличь"
            | "увеличить"
            | "понизь"
            | "повысь"
            | "добавь"
            | "добавить"
            | "наложи"
            | "накинь"
            | "накинуть"
            | "примени"
            | "измени"
            | "выстави"
            | "настрой"
            | "смести"
            | "установи"
            | "select"
            | "highlight"
            | "choose"
            | "delete"
            | "remove"
            | "clear"
            | "move"
            | "put"
            | "make"
            | "shift"
            | "nudge"
            | "adjust"
            | "change"
            | "place"
            | "go"
            | "jump"
            | "seek"
            | "split"
            | "trim"
            | "set"
            | "decrease"
            | "increase"
            | "reduce"
            | "lower"
            | "raise"
            | "apply"
            | "add"
    )
}

fn clauses(text: &str) -> Option<Vec<Intent>> {
    let words: Vec<_> = text.split_whitespace().collect();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while let Some(&word) = words.get(i) {
        let next = words.get(i + 1).copied();
        let sep = match (word, next) {
            ("после", Some("чего" | "этого"))
            | ("after", Some("that"))
            | ("и" | "а", Some("потом" | "затем" | "дальше" | "теперь"))
            | ("and", Some("then")) => 2,
            ("затем" | "потом" | "дальше" | "далее" | "then" | "afterwards", _) => 1,
            (
                "и" | "and",
                Some(
                    "масштаб"
                    | "непрозрачность"
                    | "поворот"
                    | "частота"
                    | "частоту"
                    | "силу"
                    | "сила"
                    | "scale"
                    | "opacity"
                    | "rotation"
                    | "frequency"
                    | "strength",
                ),
            ) => 1,
            ("и" | "а" | "and", Some(next)) if action(next) || matches!(next, "там" | "now" | "please" | "пожалуйста") => 1,
            ("там" | "теперь" | "now", Some(next)) if action(next) && i > start => 1,
            _ => 0,
        };
        if sep > 0 {
            parts.push(clause(&words.get(start..i)?.join(" "))?);
            i += sep;
            start = i;
        } else {
            if i > start
                && (action(word) || (word == "на" && matches!(words.get(i + 1..i + 3), Some(["его" | "ее", "место"] | ["место", "него" | "нее"]))))
                && (word != "place" || next.is_some())
                && let Some(previous) = clause(&words.get(start..i)?.join(" "))
                // A marker may have a free-form title such as "delete clip 3".
                // Only an explicit connector may end a marker command.
                && previous.id != "markers.add"
            {
                parts.push(previous);
                start = i;
            }
            i += 1;
        }
        if parts.len() >= 16 {
            return None;
        }
    }
    parts.push(clause(&words.get(start..)?.join(" "))?);
    Some(parts)
}

pub(super) fn parse(text: &str) -> Option<Intent> {
    if text.chars().count() > 512 || text.replace('%', " percent ").chars().count() > 512 {
        return None;
    }
    let n = normalize(text);
    if n.split_whitespace().any(|w| matches!(w, "не" | "нет" | "not" | "dont" | "don't" | "never" | "нельзя" | "отмена" | "никаких" | "никогда"))
        || n.contains("don t ")
        || n.starts_with("no ")
    {
        return None;
    }
    // Do not turn a minus or a fractional clip number into an ordinal.
    let mut chars = text.chars().peekable();
    let mut digit = false;
    while let Some(c) = chars.next() {
        if matches!(c, '-' | '−' | '–' | '—') && chars.clone().find(|c| !c.is_whitespace()).is_some_and(|c| c.is_ascii_digit())
            || digit && matches!(c, '.' | ',' | '/' | ':') && chars.peek().is_some_and(char::is_ascii_digit)
        {
            return None;
        }
        digit = c.is_ascii_digit();
    }
    if n.contains("по имени ") || n.contains("named ") {
        return clause(text);
    }
    let mut intents = clauses(&n)?;
    if intents.len() == 1 {
        let i = intents.pop()?;
        return (i.params.get("position").and_then(|v| v.as_str()) != Some("deleted")).then_some(i);
    }
    let mut selected = false;
    let mut deleted = false;
    let mut lost_selection = false;
    let mut steps = Vec::new();
    for mut intent in intents {
        if matches!(intent.id, "edit.clear" | "edit.rippleDelete") {
            if !selected {
                return None;
            }
            intent.params = json!({"selected":true,"ripple":intent.id=="edit.rippleDelete"});
            intent.id = "voice.deleteClip";
        }
        if !filmcraft_engine::voice_edit::plan_command_allowed(intent.id) {
            return None;
        }
        if intent.id != "voice.selectClip"
            && let Some(target) = intent.params.get("target").filter(|t| t.as_object().is_some_and(|o| !o.is_empty()))
        {
            steps.push(json!({"id":"voice.selectClip","params":{"target":target}}));
            selected = true;
        }
        if matches!(intent.id, "voice.selectClip" | "timeline.selectNextClip" | "timeline.selectPrevClip" | "timeline.selectClipAtPlayhead") {
            selected = true;
        }
        if selected {
            lost_selection = false;
        }
        if intent.id == "voice.deleteClip" {
            if !selected {
                return None;
            }
            selected = false;
            lost_selection = true;
            deleted = intent.params.get("ripple").and_then(|v| v.as_bool()) != Some(true);
        } else if lost_selection && intent.id.starts_with("voice.") && intent.id != "voice.adjustmentLayer" {
            // "delete it, split it" must never retarget the playhead.
            return None;
        } else if intent.id == "voice.reorder" {
            if intent.params.get("position").and_then(|v| v.as_str()) == Some("deleted") && !deleted {
                return None;
            }
            deleted = false;
        }
        steps.push(json!({"id":intent.id,"params":intent.params}));
    }
    if steps.len() > 16 {
        return None;
    }
    Some(Intent::new("voice.plan", json!({"steps":steps})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jarvis_cleanup_requests_analyze_the_selection_before_any_cuts() {
        for phrase in [
            "удали дубли лишние",
            "убери все лишние дубли из выделенных клипов",
            "вырежи повторы из клипа",
            "remove repeated takes from the selected clips",
            "cut out extra duplicate takes",
        ] {
            assert_eq!(parse(phrase).map(|i| i.id), Some("jarvis.cleanupDuplicates"), "{phrase}");
        }
        for phrase in [
            "удали тишину из клипов",
            "вырежи тишину из выделенного клипа",
            "убрать все паузы из этих клипов",
            "remove silent gaps from the selected clip",
            "cut out all pauses",
        ] {
            assert_eq!(parse(phrase).map(|i| i.id), Some("jarvis.cleanupSilence"), "{phrase}");
        }
        for phrase in
            ["удали тишину из", "удали дубли кроме первого", "не удаляй паузы", "remove silence then delete clip 2", "вырежи тишину из второго клипа и сохрани"]
        {
            assert!(parse(phrase).is_none(), "{phrase}");
        }
    }

    #[test]
    fn jarvis_spoken_moves_and_ripple_variants() {
        for (phrase, expected) in [
            ("подвинь выделенный клип вправо на 7 кадров", json!({"frames":7})),
            ("сдвинь его на две секунды влево", json!({"seconds":-2.0})),
            ("move the selected clips right by two seconds", json!({"seconds":2.0})),
            ("shift clip 3 left 12 frames", json!({"target":{"ordinal":3},"frames":-12})),
            ("перемести второй клип на 5 кадров назад", json!({"target":{"ordinal":2},"frames":-5})),
        ] {
            assert_eq!(parse(phrase), Some(Intent::new("voice.moveClip", expected)), "{phrase}");
        }
        for phrase in ["удали со сдвигом второй клип", "убери второй клип без пустоты", "ripple delete clip 2", "delete clip 2 and close the gap"]
        {
            assert_eq!(parse(phrase), Some(Intent::new("voice.deleteClip", json!({"target":{"ordinal":2},"ripple":true}))), "{phrase}");
        }
        for phrase in [
            "подвинь его вправо влево на 3 кадра",
            "shift clip 3 left 0 frames",
            "перемести клип на 9999999 кадров вправо",
            "delete clip 2 and close the gap except audio",
        ] {
            assert!(parse(phrase).is_none(), "{phrase}");
        }
    }

    #[test]
    fn jarvis_spoken_parameters_apply_to_the_new_effect_and_undo_once() {
        let mut session = filmcraft_engine::Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        let before = session.project.clone();
        let clip = session.active_sequence().unwrap().video_tracks[0].items[1].id;
        for phrase in [
            "выдели второй клип и накинь эффект шейкер затем частота 8 и сила 55 процентов",
            "выдели второй клип, добавь шейкер, установи частоту на 8 и поставь силу на 55",
            "select clip 2 then add effect shaker then set frequency to 8 and strength to 55 percent",
        ] {
            let i = parse(phrase).unwrap_or_else(|| panic!("{phrase}"));
            assert_eq!(i.id, "voice.plan", "{phrase}");
            session.execute(i.id, i.params).unwrap_or_else(|e| panic!("{phrase}: {e}"));
            let c = session.active_sequence().unwrap().find_item(clip).unwrap().1;
            let fx = c.effects.iter().rev().find(|e| e.effect == "shaker").unwrap();
            assert_eq!(fx.f64_at("frequency", c.source_in), 8.);
            assert_eq!(fx.f64_at("strength", c.source_in), 55.);
            session.execute("edit.undo", json!({})).unwrap();
            assert_eq!(session.project, before);
        }
        for (phrase, ef, param) in [
            ("масштаб 125 процентов", "motion", "scale"),
            ("в эффекте шейкер частота на 3", "shaker", "frequency"),
            ("effect shaker strength to 35", "shaker", "strength"),
            ("на втором клипе поставь контраст на 20", "brightness_contrast", "contrast"),
            ("установи степень размытия на 5 в эффекте размытие по гауссу", "gaussian_blur", "blurriness"),
        ] {
            let i = parse(phrase).unwrap_or_else(|| panic!("{phrase}"));
            assert_eq!(i.params["effect"], ef, "{phrase}");
            assert_eq!(i.params["param"], param, "{phrase}");
        }
    }

    #[test]
    fn jarvis_spoken_chain_edits_the_original_clip_and_undo_restores_the_demo() {
        let mut session = filmcraft_engine::Session::default();
        session.execute("file.openDemoProject", json!({})).unwrap();
        let before = session.project.clone();
        let q = session.active_sequence().unwrap().clone();
        let second = &q.video_tracks[0].items[1];
        let third = &q.video_tracks[0].items[2];
        for phrase in [
            "сдвинуть кадр на второй, там выделить второй клип, удалить его, подвинуть на место него третий",
            "сдвинься на второй кадр, выдели второй клип, удали его, подвинь на его место третий",
            "go to the second frame, select the second clip, delete it and move the third one in its place",
            "delete clip 2 v1 then move clip 3 in its place",
        ] {
            let intent = parse(phrase).unwrap_or_else(|| panic!("{phrase}"));
            session.execute(intent.id, intent.params).unwrap_or_else(|e| panic!("{phrase}: {e}"));
            let q = session.active_sequence().unwrap();
            assert_eq!(q.find_item(third.id).unwrap().1.start, second.start, "{phrase}");
            assert!(q.find_item(second.id).is_none());
            session.execute("edit.undo", json!({})).unwrap();
            assert_eq!(session.project, before);
        }
    }

    #[test]
    fn jarvis_chain_mutations_are_bounded_and_do_not_panic() {
        for phrase in ["выбери 2-й клип, удали его, на его место поставь третий", "go to frame 10000 then select clip 42 on v2 then remove it"]
        {
            for i in 0..phrase.len() {
                let mut bytes = phrase.as_bytes().to_vec();
                bytes[i] ^= 1 << (i % 8);
                for input in [&bytes[..], &phrase.as_bytes()[..i]] {
                    let text = String::from_utf8_lossy(input);
                    assert!(std::panic::catch_unwind(|| parse(&text)).is_ok(), "{text}");
                }
            }
        }
        for phrase in ["выдели 1 клип и ".repeat(18), format!("delete clip {}", "9".repeat(513))] {
            assert!(parse(&phrase).is_none());
        }
    }

    #[test]
    fn jarvis_frame_delete_replace_bilingual_and_unpunctuated() {
        for phrase in [
            "сдвинься на второй кадр, выдели второй клип, удали его, подвинь на его место третий",
            "сдвинуть кадр на второй, там выделить второй клип, удалить его, подвинуть на место него третий",
            "перейди на 2-й кадр выбери клип номер два убери его поставь третий клип на его место",
            "перейди на второй кадр затем выдели второй клип, удали его, на его место поставь третий клип",
            "go to the second frame, select the second clip, delete it and move the third one in its place",
            "move the playhead to frame 2 then select clip 2 then remove it then put clip 3 there",
        ] {
            let i = parse(phrase).unwrap_or_else(|| panic!("{phrase}"));
            assert_eq!(i.id, "voice.plan", "{phrase}");
            let steps = i.params["steps"].as_array().unwrap();
            assert_eq!(steps.len(), 5, "{phrase}: {steps:?}");
            assert_eq!(steps[0], json!({"id":"playhead.set","params":{"frame":1}}));
            assert_eq!(steps[1]["params"]["target"]["ordinal"], 2);
            assert_eq!(steps[2]["id"], "voice.deleteClip");
            assert_eq!(steps[3]["params"]["target"]["ordinal"], 3);
            assert_eq!(steps[4]["params"]["position"], "deleted");
        }
    }

    #[test]
    fn jarvis_explicit_ordinals_and_positions() {
        for (phrase, id, n) in [
            ("удали двадцать пятый клип", "voice.deleteClip", 25),
            ("выдели 11-й клип", "voice.selectClip", 11),
            ("select the twenty third clip", "voice.selectClip", 23),
            ("удали клип номер 10000", "voice.deleteClip", 10000),
            ("delete the 42nd clip", "voice.deleteClip", 42),
            ("переставь сорок второй клип на третье место", "voice.reorder", 42),
            ("move clip 19 to position 3", "voice.reorder", 19),
            ("move the 42nd clip to third place", "voice.reorder", 42),
            ("двенадцатый клип сделай третьим", "voice.reorder", 12),
        ] {
            let i = parse(phrase).unwrap_or_else(|| panic!("{phrase}"));
            assert_eq!(i.id, id, "{phrase}");
            assert_eq!(i.params["target"]["ordinal"], n, "{phrase}");
            if id == "voice.reorder" {
                assert_eq!(i.params["position"], 3, "{phrase}");
            }
        }
        for n in 1..=1000 {
            for phrase in [format!("удали клип номер {n}"), format!("delete clip number {n}")] {
                let i = parse(&phrase).unwrap();
                assert_eq!(i.id, "voice.deleteClip");
                assert_eq!(i.params["target"]["ordinal"], n);
            }
        }
    }

    #[test]
    fn jarvis_marker_titles_cannot_become_implicit_edits() {
        for (phrase, title) in [
            ("add marker delete clip 3", "delete clip 3"),
            ("добавь маркер удали второй клип", "удали второй клип"),
            ("set marker review remove clip 4", "review remove clip 4"),
        ] {
            let i = parse(phrase).unwrap_or_else(|| panic!("{phrase}"));
            assert_eq!(i.id, "markers.add", "{phrase}");
            assert_eq!(i.params["name"], title, "{phrase}");
        }
        let i = parse("add marker then delete clip 3").unwrap();
        assert_eq!(i.id, "voice.plan");
        assert_eq!(i.params["steps"][2]["id"], "voice.deleteClip");
    }

    #[test]
    fn jarvis_incomplete_and_conflicting_track_references_are_rejected() {
        for phrase in [
            "удали второй клип на дорожке",
            "удали второй клип на",
            "удали второй клип на видео",
            "delete clip 2 on track",
            "delete clip 2 on track number",
            "delete second audio clip on V1",
            "удали второй видео клип на a1",
            "удали второй аудио клип на второй видеодорожке",
            "select clip 1 then delete second video clip on audio track 2",
        ] {
            assert!(parse(phrase).is_none(), "{phrase}");
        }
        for phrase in ["delete second audio clip on track A1", "delete clip 2 on audio track number 1", "удали второй клип на первой аудиодорожке"]
        {
            let i = parse(phrase).unwrap_or_else(|| panic!("{phrase}"));
            assert_eq!(i.params["target"], json!({"ordinal":2,"kind":"audio","track":1}), "{phrase}");
        }
    }

    #[test]
    fn jarvis_invalid_or_incomplete_timeline_edits_never_run_a_prefix() {
        for phrase in [
            "удали клип номер 0",
            "выдели 2-й клип и не удаляй его",
            "удали 2,5 клипа",
            "удали 1 2 клип",
            "удали 2 клип на v2 на v3",
            "удали 2 клип под курсором",
            "удали его и второй клип",
            "удали его третий клип",
            "выбери первый клип, удали его со сдвигом, уменьши его масштаб на 20 процентов",
            "delete clip 5 and do not delete clip 7",
            "delete the 11st clip",
            "перейди на минус второй кадр",
            "удали клип номер - 42",
            "delete clip 18446744073709551616",
            "удали первый клип и сделай что нибудь",
            "выдели второй клип, поставь на его место третий",
            "удали второй клип, разрежь его пополам",
            "delete clip 2 then move clip 3 in its place then export everything",
            "подвинь на его место третий",
        ] {
            assert!(parse(phrase).is_none(), "{phrase}");
        }
    }

    #[test]
    fn jarvis_conversation_variants_and_chains() {
        for text in [
            "хочу на втором клипе сделать яркость поменьше на 20 процентов",
            "на втором клипе уменьши яркость на 20 процентов",
            "понизь яркость на 20 процентов на втором клипе",
        ] {
            let i = parse(text).unwrap();
            assert_eq!(i.id, "voice.parameter", "{text}");
            assert_eq!(i.params["target"]["ordinal"], 2);
            assert_eq!(i.params["value"], -20.0);
        }
        for text in [
            "выдели второй клип потом уменьши его масштаб на 20 процентов после чего разрежь его пополам",
            "select second clip then reduce scale by 20 percent and then split it in half",
        ] {
            let i = parse(text).unwrap();
            assert_eq!(i.id, "voice.plan");
            let steps = i.params["steps"].as_array().unwrap();
            assert_eq!(steps.len(), 3);
            assert_eq!(steps[2]["id"], "voice.splitHalf");
        }
        for text in ["уменьши масштаб на двадцать пять процентов", "reduce scale by twenty five percent", "уменши масштаб на 25 процентов"]
        {
            assert_eq!(parse(text).unwrap().params["value"], -25.0, "{text}");
        }
        let i = parse("на втором клипе уменьши яркость на 20 процентов потом разрежь его пополам").unwrap();
        assert_eq!(i.params["steps"][0]["id"], "voice.selectClip");
        assert_eq!(i.params["steps"][0]["params"]["target"]["ordinal"], 2);
        assert_eq!(parse("could you please lower brightness by 20 percent").unwrap().id, "voice.parameter");
    }
    #[test]
    fn jarvis_conversation_never_drops_unknown_or_negative_clauses() {
        for text in [
            "уменьши яркость на 20 процентов потом что то там сделай",
            "выдели второй клип потом не удаляй его",
            "выдели второй клип потом удали неизвестное",
            "хочу яркость поменьше",
            "выдели второй клип потом сделай эдит",
            "выдели второй клип потом отмени",
            "уменьши масштаб на -20 процентов",
            "выдели второй клип потом",
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
    }
}
