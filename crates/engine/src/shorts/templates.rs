//! Only styling is portable across projects. Never store paths, keys or source IDs.
use super::*;

fn name(p: &Value) -> Result<&str> {
    p.get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 256 && s.chars().count() <= 64 && !s.chars().any(char::is_control))
        .ok_or_else(|| err("Use a template name of 1–64 characters"))
}
pub(super) fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let valid = s.prefs.shorts_templates.iter().filter(|(k, v)| k.len() <= 256 && v.validate().is_ok()).take(32).collect::<std::collections::BTreeMap<_, _>>();
    Ok(json!(valid))
}
pub(super) fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let name = name(p)?;
    if s.prefs.shorts_templates.len() >= 32 && !s.prefs.shorts_templates.contains_key(name) {
        return Err(err("Maximum 32 templates"));
    }
    let options: Options = serde::Deserialize::deserialize(p.get("options").ok_or_else(|| err("Missing style settings"))?).map_err(|e| err(e.to_string()))?;
    options.validate()?;
    let mut prefs = s.prefs.clone();
    prefs.shorts_templates.insert(name.into(), options);
    s.set_prefs(prefs).map_err(|e| err(e.to_string()))?;
    list(s, p)
}
pub(super) fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let mut prefs = s.prefs.clone();
    prefs.shorts_templates.remove(name(p)?).ok_or_else(|| err("Template not found"))?;
    s.set_prefs(prefs).map_err(|e| err(e.to_string()))?;
    list(s, p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn styles_roundtrip_without_source_or_secret() {
        let mut s = Session::default();
        let data = json!({"name":"Мой стиль","options":{"layouts":["cameraTop","cameraBottom","pip"],"accent":[5,140,11],"words":4,"captionOffsetY":-127}});
        s.execute("shorts.saveTemplate", data).unwrap();
        let mut prefs = s.prefs.to_value();
        prefs["shortsTemplates"]["broken"] = json!({"size":"invalid"});
        prefs["shortsTemplates"]["bad rect"] = json!({"cameraRect":[99,0,50,5]});
        prefs["shortsTemplates"]["bad offset"] = json!({"format":"1:1","captionOffsetY":-1081});
        prefs["general"]["interfaceLanguage"] = json!("ru");
        let restored = crate::autosave::Preferences::from_value(prefs);
        assert_eq!(restored.shorts_templates.len(), 1);
        assert_eq!(restored.general.interface_language, "ru");
        let style = &restored.shorts_templates["Мой стиль"];
        assert_eq!(style.layouts.len(), 3);
        assert_eq!(style.accent, [5, 140, 11]);
        assert_eq!(style.words, 4);
        assert_eq!(style.caption_offset_y, -127);
        for bad in [json!({"name":" ","options":{}}), json!({"name":"n","options":{"cameraRect":[80,10,40,40]}}), json!({"name":"n","options":{"words":-5}})] {
            assert!(s.execute("shorts.saveTemplate", bad).is_err());
        }
        assert_eq!(s.execute("shorts.deleteTemplate", json!({"name":"Мой стиль"})).unwrap(), json!({}));
    }
}
