//! Compact effect-control utterances. Never infer a clip number from a value.
//! Unqualified controls use a small list of unambiguous defaults or the explicitly
//! selected effect, with all values checked against the real parameter definitions.
use super::{Intent, effect_name, property_value};
use serde_json::json;

fn control(label: &str) -> Option<(&'static str, &'static str)> {
    Some(match label {
        "масштаб" | "размер" | "scale" => ("motion", "scale"),
        "поворот" | "вращение" | "rotation" => ("motion", "rotation"),
        "непрозрачность" | "opacity" => ("opacity", "opacity"),
        "яркость" | "brightness" => ("brightness_contrast", "brightness"),
        "контраст" | "контрастность" | "contrast" => ("brightness_contrast", "contrast"),
        "размытие" | "радиус размытия" | "сила размытия" | "степень размытия" | "blur" | "blurriness" => {
            ("gaussian_blur", "blurriness")
        }
        "частота" | "частоту" | "частота тряски" | "частоту тряски" | "frequency" => ("shaker", "frequency"),
        "сила тряски" | "силу тряски" | "интенсивность тряски" | "shake strength" => ("shaker", "strength"),
        "сила" | "силу" | "strength" => ("shaker", "strength"),
        "вспышка" | "вспышку" | "flash" => ("shaker", "flash"),
        "амплитуда" | "амплитуду" | "амплитуда тряски" | "position amount" => ("shaker", "amount"),
        "громкость" | "громкость звука" | "volume" => ("volume", "level"),
        _ => return None,
    })
}

pub(super) fn parse(text: &str) -> Option<Intent> {
    if let Some(value) = text.strip_prefix("поверни на ").or_else(|| text.strip_prefix("rotate by ")) {
        let mut result = property_value(Some("motion"), "rotation", value)?;
        result.params["ensure"] = json!(true);
        result.params["op"] = json!("add");
        return Some(result);
    }
    let mut body = ["установи ", "поставь ", "измени ", "поменяй ", "выстави ", "сделай ", "настрой ", "set ", "change ", "adjust "]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        .unwrap_or(text);
    let mut named = None;
    if let Some((settings, name)) = [" в эффекте ", " у эффекта ", " in effect ", " for effect "].iter().find_map(|sep| body.split_once(sep)) {
        named = Some(effect_name(name)?);
        body = settings;
    } else if let Some(rest) = ["в эффекте ", "эффект ", "у эффекта ", "effect ", "in effect "].iter().find_map(|p| body.strip_prefix(p))
    {
        // Longest exact effect name wins (e.g. "brightness and contrast").
        let (id, settings) = rest.rmatch_indices(' ').find_map(|(i, _)| {
            let (name, settings) = rest.split_at(i);
            Some((effect_name(name)?, settings.trim_start()))
        })?;
        named = Some(id);
        body = settings;
    }
    let body = ["параметр ", "настройка ", "параметры ", "parameter "].iter().find_map(|p| body.strip_prefix(p)).unwrap_or(body);
    let (label, value) = [" на ", " до ", " значение ", " to ", " at "].iter().find_map(|sep| body.split_once(sep)).or_else(|| {
        body.match_indices(' ').find_map(|(i, _)| {
            let (label, value) = body.split_at(i);
            let n = value.split_whitespace().next()?;
            (matches!(n, "минус" | "minus" | "включено" | "выключено" | "on" | "off") || super::super::number(n).is_some())
                .then_some((label, value.trim_start()))
        })
    })?;
    let (default, canonical) = control(label).unwrap_or(("", label));
    if named.is_none() && default.is_empty() && !text.contains("параметр ") && !text.contains("parameter ") {
        return None;
    }
    let effect = named.or_else(|| (!default.is_empty()).then_some(default));
    let param = if named.is_some() && named != Some(default) && !default.is_empty() { label } else { canonical };
    let mut result = property_value(effect, param, value)?;
    if named.is_none() && matches!(effect, Some("motion" | "opacity" | "brightness_contrast" | "gaussian_blur" | "volume")) {
        result.params["ensure"] = json!(true);
        result.params["op"] = json!("set");
    }
    Some(result)
}

// Check the spoken unit before discarding it. In particular 10% volume must
// never become +10 dB. The render mixer treats -96 dB as digital silence.
pub(super) fn numeric_value(effect: Option<&str>, param: &filmcraft_project::effect::ParamDef, value: &str) -> Option<f64> {
    use filmcraft_project::effect::ParamKind;
    let unit = match &param.kind {
        ParamKind::Float { unit, .. } => *unit,
        ParamKind::Angle => "°",
        _ => return None,
    };
    let (digits, suffix) = value.rsplit_once(' ').unwrap_or((value, ""));
    let is_level = effect == Some("volume") && param.id == "level";
    let percent = matches!(suffix, "процентов" | "процента" | "процент" | "percent");
    let value = match suffix {
        "процентов" | "процента" | "процент" | "percent" => {
            if !is_level && unit != "%" && !matches!(param.id, "scale" | "brightness" | "contrast" | "opacity") {
                return None;
            }
            digits
        }
        "дб" | "db" | "децибел" | "децибела" | "децибелов" if unit == "dB" => digits,
        "градус" | "градусов" | "градуса" | "degrees" | "degree" if unit == "°" => digits,
        "герц" | "гц" | "hz" if unit == "Hz" => digits,
        _ => value,
    };
    let (sign, v) = if let Some(v) = value.strip_prefix("минус ").or_else(|| value.strip_prefix("minus ")) { (-1., v) } else { (1., value) };
    let n = if let Some((a, b)) = v.split_once(" точка ").or_else(|| v.split_once(" point ")) {
        format!("{}.{}", super::super::number(a)?, super::super::number(b)?).parse::<f64>().ok()?
    } else {
        super::super::number(v)? as f64
    };
    let n = n * sign;
    if is_level && percent {
        return match n {
            0.0 => Some(-96.0),
            x if x > 0.0 && x <= 100.0 => Some(20.0 * (x / 100.0).log10()),
            _ => None,
        };
    }
    Some(n)
}

#[cfg(test)]
mod tests {
    use crate::jarvis::grammar::parse;

    #[test]
    fn spoken_units_match_the_parameter_and_volume_uses_linear_percentages() {
        for (request, db) in [
            ("громкость 0%", -96.0),
            ("громкость 10 процентов", -20.0),
            ("volume 50 percent", -6.020599913279624),
            ("установи громкость на сто процентов", 0.0),
            ("громкость минус шесть децибел", -6.0),
            ("volume 3 dB", 3.0),
        ] {
            let cmd = parse(request).unwrap();
            assert_eq!(cmd.id, "voice.parameter");
            assert_eq!(cmd.params["param"], "level");
            assert!((cmd.params["value"].as_f64().unwrap() - db).abs() < 0.00001, "{request}");
        }
        assert_eq!(parse("поверни на 90 градусов").unwrap().params["op"], "add");
        for bad in ["громкость 10 герц", "громкость минус 1 процент", "volume 120%", "частота 8 дб", "сила 15 градусов", "rotate by 90 percent"]
        {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
}
