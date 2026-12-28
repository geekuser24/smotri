//! Clip numbers identify sources. Position numbers describe destinations.
use super::{Intent, Value, json, ordinal, target};

fn frame(s: &str) -> Option<Intent> {
    let rest = [
        "сдвинься ",
        "сдвинуться ",
        "сместись ",
        "перейди ",
        "перейти ",
        "переместись ",
        "переместиться ",
        "перескочи ",
        "прыгни ",
        "сдвинь ",
        "сдвинуть ",
        "подвинь ",
        "передвинь ",
        "передвинуть ",
        "перемести ",
        "переместить ",
        "поставь ",
        "поставить ",
        "go ",
        "jump ",
        "move ",
        "seek ",
        "set ",
    ]
    .iter()
    .find_map(|a| s.strip_prefix(a))?;
    let rest =
        ["курсор ", "плейхед ", "ползунок ", "таймлайн ", "the playhead ", "playhead ", "cursor "].iter().find_map(|a| rest.strip_prefix(a)).unwrap_or(rest);
    let num = if let Some(num) = rest.strip_prefix("кадр на ").or_else(|| rest.strip_prefix("frame to ")) {
        num
    } else {
        let rest = ["на ", "к ", "to the ", "to "].iter().find_map(|a| rest.strip_prefix(a))?;
        rest.strip_suffix(" кадр")
            .or_else(|| rest.strip_suffix(" кадру"))
            .or_else(|| rest.strip_suffix(" frame"))
            .or_else(|| rest.strip_prefix("кадр "))
            .or_else(|| rest.strip_prefix("frame "))?
    };
    let num = num.strip_prefix("номер ").or_else(|| num.strip_prefix("number ")).unwrap_or(num);
    let n = ordinal(num).or_else(|| num.parse::<i64>().ok().filter(|n| (1..=100_000_000).contains(n)))?;
    Some(Intent::new("playhead.set", json!({"frame":n.checked_sub(1)?})))
}

fn explicit(s: &str) -> Option<Value> {
    let s = s.strip_suffix(" one").filter(|base| ordinal(base.strip_prefix("the ").unwrap_or(base)).is_some()).unwrap_or(s);
    if s.split_whitespace().any(|w| matches!(w, "его" | "ее" | "ему" | "it" | "selected" | "выделенный")) {
        return None;
    }
    let t = target(s)?;
    (t.get("ordinal").is_some() || t.get("name").is_some() || t.get("atPlayhead").is_some()).then_some(t)
}

fn delete(s: &str) -> Option<Intent> {
    let (verb, rest) = s.strip_prefix("ripple delete ").map(|rest| ("ripple", rest)).or_else(|| s.split_once(' '))?;
    if !matches!(verb, "удали" | "удалить" | "убери" | "убрать" | "сотри" | "стереть" | "delete" | "remove" | "clear" | "ripple")
    {
        return None;
    }
    let prefix = ["со сдвигом ", "со смещением ", "без зазора ", "с закрытием зазора "].iter().find_map(|s| rest.strip_prefix(s));
    let suffix = [
        " со сдвигом",
        " со смещением",
        " с последующим сдвигом",
        " со сдвигом влево",
        " без зазора",
        " без пустоты",
        " с закрытием зазора",
        " и закрой зазор",
        " и закрой пробел",
        " and close the gap",
        " and close gap",
    ]
    .iter()
    .find_map(|a| rest.strip_suffix(a));
    let source = prefix.or(suffix).unwrap_or(rest);
    let ripple = verb == "ripple" || prefix.is_some() || suffix.is_some();
    if matches!(
        source,
        "выделенные клипы"
            | "выбранные клипы"
            | "выделенное"
            | "выделение"
            | "их"
            | "the selected clips"
            | "selected clips"
            | "them"
            | "selection"
    ) {
        return Some(Intent::new(if ripple { "edit.rippleDelete" } else { "edit.clear" }, json!({})));
    }
    let mut params = if matches!(
        source,
        "его"
            | "ее"
            | "выделенный"
            | "выбранный клип"
            | "выделенный клип"
            | "этот клип"
            | "it"
            | "that clip"
            | "the selected clip"
            | "selected clip"
            | "this clip"
    ) {
        json!({"selected":true})
    } else {
        json!({"target":explicit(source)?})
    };
    if ripple {
        params["ripple"] = json!(true);
    }
    Some(Intent::new("voice.deleteClip", params))
}

// Numbers identifying clips must stay distinct from offsets. Require a
// direction and a unit, never guess whether “move clip 2” means two frames.
fn relative_move(s: &str) -> Option<Intent> {
    let (verb, rest) = s.split_once(' ')?;
    if !matches!(
        verb,
        "подвинь"
            | "подвинуть"
            | "сдвинь"
            | "сдвинуть"
            | "перемести"
            | "переместить"
            | "передвинь"
            | "передвинуть"
            | "смести"
            | "сместить"
            | "move"
            | "shift"
            | "nudge"
    ) {
        return None;
    }
    let words: Vec<_> = rest.split_whitespace().collect();
    let mut dir = None;
    let mut remaining = Vec::new();
    for word in words {
        let factor = match word {
            "вправо" | "правее" | "вперед" | "позже" | "right" | "forward" | "later" => 1,
            "влево" | "левее" | "назад" | "раньше" | "left" | "back" | "backward" | "earlier" => -1,
            _ => {
                remaining.push(word);
                continue;
            }
        };
        if dir.replace(factor).is_some() {
            return None;
        }
    }
    let sign = dir?;
    let unit = remaining.pop()?;
    let (at, n) = [2, 1].into_iter().find_map(|len| {
        let at = remaining.len().checked_sub(len)?;
        Some((at, super::seconds_number(&remaining.get(at..)?.join(" "))?))
    })?;
    if n <= 0.0 {
        return None;
    }
    remaining.truncate(at);
    if matches!(remaining.last(), Some(&"на" | &"by")) {
        remaining.pop();
    }
    let mut params = match unit {
        "кадр" | "кадра" | "кадров" | "frame" | "frames" if n.fract() == 0.0 && n <= 100_000.0 => json!({"frames":(n as i64)*i64::from(sign)}),
        "секунду" | "секунды" | "секунд" | "сек" | "second" | "seconds" if n <= 86400.0 => json!({"seconds":n*f64::from(sign)}),
        _ => return None,
    };
    let source = remaining.join(" ");
    if !matches!(
        source.as_str(),
        "" | "клип"
            | "клипы"
            | "его"
            | "ее"
            | "их"
            | "выделение"
            | "выделенное"
            | "выделенный"
            | "выделенный клип"
            | "выделенные клипы"
            | "выбранный клип"
            | "выбранные клипы"
            | "этот клип"
            | "it"
            | "them"
            | "clip"
            | "clips"
            | "the clip"
            | "this clip"
            | "the selected clip"
            | "selected clip"
            | "selected clips"
            | "the selected clips"
            | "selection"
    ) {
        params["target"] = explicit(&source)?;
    }
    Some(Intent::new("voice.moveClip", params))
}

fn position(s: &str) -> Option<i64> {
    let s = ["на место ", "на позицию ", "на ", "в ", "to the ", "to ", "in ", "into "].iter().find_map(|a| s.strip_prefix(a)).unwrap_or(s);
    let s = s.strip_prefix("position ").or_else(|| s.strip_prefix("the ")).unwrap_or(s);
    let s = [" место", " позицию", " position", " place", " slot", " клипа"].iter().find_map(|a| s.strip_suffix(a)).unwrap_or(s);
    if matches!(s, "начало" | "самое начало" | "начале" | "начало первого" | "start" | "front") {
        Some(1)
    } else {
        ordinal(s)
    }
}

fn reorder(s: &str) -> Option<Intent> {
    let verbs = [
        "сделай",
        "сделать",
        "подвинь",
        "подвинуть",
        "сдвинь",
        "сдвинуть",
        "перемести",
        "переместить",
        "перенеси",
        "перенести",
        "передвинь",
        "передвинуть",
        "переставь",
        "переставить",
        "поставь",
        "поставить",
        "помести",
        "поместить",
        "move",
        "put",
        "shift",
        "make",
        "place",
    ];
    let (a, b) = s.split_once(' ')?;
    let vacancies = [
        "на его место",
        "на ее место",
        "на место него",
        "на место нее",
        "на освободившееся место",
        "на пустое место",
        "вместо него",
        "вместо нее",
        "на место удаленного клипа",
        "туда",
        "in its place",
        "into its place",
        "in its spot",
        "to its place",
        "to its spot",
        "into that gap",
        "there",
        "in that position",
    ];
    let replacement = |src: &str| Some(Intent::new("voice.reorder", json!({"target":explicit(src)?,"position":"deleted"})));
    for slot in vacancies {
        if let Some(rest) = s.strip_prefix(slot).and_then(|r| r.strip_prefix(' '))
            && let Some((verb, src)) = rest.split_once(' ')
            && verbs.contains(&verb)
        {
            return replacement(src);
        }
    }
    let (source, pos) = if verbs.contains(&a) {
        for slot in vacancies {
            if let Some(source) = b.strip_prefix(slot).and_then(|r| r.strip_prefix(' ')).or_else(|| b.strip_suffix(slot).and_then(|r| r.strip_suffix(' '))) {
                return replacement(source);
            }
        }
        b.match_indices(' ').find_map(|(i, _)| {
            let (src, dest) = b.split_at(i);
            let d = dest.trim();
            // A bare number after "clip" identifies a source, never an implicit destination.
            if !d.contains(' ')
                && !matches!(d, "первым" | "вторым" | "третьим" | "четвертым" | "пятым" | "first" | "second" | "third")
                && !src.ends_with(" клип")
                && !src.ends_with(" clip")
            {
                return None;
            }
            let pos = position(d)?;
            let source = if matches!(src, "его" | "ее" | "этот клип" | "выделенный клип" | "it" | "the selected clip") {
                json!({})
            } else {
                explicit(src)?
            };
            Some((source, pos))
        })?
    } else {
        let (src, dest) = verbs.iter().find_map(|verb| s.split_once(&format!(" {verb} ")))?;
        if vacancies.contains(&dest) {
            return replacement(src);
        }
        (explicit(src)?, position(dest)?)
    };
    let mut params = json!({"target":source,"position":pos});
    if source.as_object().is_some_and(|o| o.is_empty()) {
        params["selected"] = json!(true);
    }
    Some(Intent::new("voice.reorder", params))
}
pub(super) fn parse(s: &str) -> Option<Intent> {
    frame(s).or_else(|| relative_move(s)).or_else(|| delete(s)).or_else(|| reorder(s))
}
