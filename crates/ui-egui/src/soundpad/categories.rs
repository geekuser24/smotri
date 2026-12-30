//! Stable Smotri Sounds filters. The visible query and the catalog selector are independent.
use super::{FilmcraftApp, i18n};

const IDS: [&str; 16] = [
    "all",
    "memes",
    "voices",
    "games",
    "reactions",
    "animals",
    "alerts",
    "impacts",
    "transitions",
    "foley",
    "atmospheres",
    "ru",
    "us",
    "uk",
    "bank",
    "originals",
];

// Each row follows IDS. Keep the region codes independent of the interface locale
// (the "uk" filter means United Kingdom, the "uk" UI locale means Ukrainian).
#[rustfmt::skip]
fn labels(code: &str) -> &'static [&'static str; IDS.len()] {
    match code {
        "ru" => &["Все категории", "Мемы", "Голоса", "Игры", "Реакции", "Животные", "Сигналы", "Удары", "Переходы", "Предметы и шаги", "Атмосферы", "Россия", "США", "Великобритания", "SFX Bank", "Оригиналы Smotri"],
        "uk" => &["Усі категорії", "Меми", "Голоси", "Ігри", "Реакції", "Тварини", "Сигнали", "Удари", "Переходи", "Предмети й кроки", "Атмосфери", "Росія", "США", "Велика Британія", "SFX Bank", "Оригінали Smotri"],
        "es" => &["Todas las categorías", "Memes", "Voces", "Juegos", "Reacciones", "Animales", "Alertas", "Impactos", "Transiciones", "Efectos de sala", "Ambientes", "Rusia", "Estados Unidos", "Reino Unido", "SFX Bank", "Originales de Smotri"],
        "pt-br" => &["Todas as categorias", "Memes", "Vozes", "Jogos", "Reações", "Animais", "Alertas", "Impactos", "Transições", "Foley", "Ambientes", "Rússia", "Estados Unidos", "Reino Unido", "SFX Bank", "Originais da Smotri"],
        "de" => &["Alle Kategorien", "Memes", "Stimmen", "Spiele", "Reaktionen", "Tiere", "Signale", "Schläge", "Übergänge", "Geräusche", "Atmosphäre", "Russland", "USA", "Vereinigtes Königreich", "SFX Bank", "Smotri-Originale"],
        "fr" => &["Toutes les catégories", "Mèmes", "Voix", "Jeux", "Réactions", "Animaux", "Alertes", "Impacts", "Transitions", "Bruitages", "Ambiances", "Russie", "États-Unis", "Royaume-Uni", "SFX Bank", "Créations Smotri"],
        "it" => &["Tutte le categorie", "Meme", "Voci", "Giochi", "Reazioni", "Animali", "Avvisi", "Impatti", "Transizioni", "Rumori di scena", "Ambienti", "Russia", "Stati Uniti", "Regno Unito", "SFX Bank", "Originali Smotri"],
        "id" => &["Semua kategori", "Meme", "Suara manusia", "Gim", "Reaksi", "Hewan", "Peringatan", "Benturan", "Transisi", "Bunyi benda", "Suasana", "Rusia", "Amerika Serikat", "Britania Raya", "SFX Bank", "Karya asli Smotri"],
        "ja" => &["すべてのカテゴリ", "ミーム", "声", "ゲーム", "リアクション", "動物", "通知音", "衝撃音", "トランジション", "フォーリー", "環境音", "ロシア", "アメリカ", "イギリス", "SFX Bank", "Smotri オリジナル"],
        "ko" => &["모든 카테고리", "밈", "목소리", "게임", "반응", "동물", "알림음", "충격음", "전환", "폴리 사운드", "환경음", "러시아", "미국", "영국", "SFX Bank", "Smotri 오리지널"],
        "zh-cn" => &["所有类别", "网络热梗", "人声", "游戏", "反应", "动物", "提示音", "撞击声", "转场", "拟音", "环境音", "俄罗斯", "美国", "英国", "SFX Bank", "Smotri 原创"],
        _ => &["All categories", "Memes", "Voices", "Games", "Reactions", "Animals", "Alerts", "Impacts", "Transitions", "Foley", "Ambience", "Russia", "United States", "United Kingdom", "SFX Bank", "Smotri originals"],
    }
}

pub(super) fn parse(value: &serde_json::Value) -> Result<Option<&'static str>, String> {
    let id = value.as_str().and_then(|s| IDS.into_iter().find(|&id| id == s)).ok_or("Invalid Smotri Sounds category")?;
    Ok((id != "all").then_some(id))
}

pub(super) fn picker(app: &mut FilmcraftApp, ui: &mut egui::Ui) -> Option<&'static str> {
    let current = app.soundpad.category.unwrap_or("all");
    let mut selected = current;
    let names = labels(i18n::current().code());
    let shown = IDS.into_iter().zip(names).find_map(|(id, &name)| (current == id).then_some(name)).unwrap_or(current);
    let screen = ui.ctx().content_rect();
    let row = ui.max_rect();
    let height = ((screen.bottom() - row.bottom()).max(row.top() - screen.top()) - 20.).clamp(64., 482.);
    let picker = egui::ComboBox::from_id_salt("soundpad.category")
        .selected_text(egui::RichText::new(shown).size(12.5))
        .width(ui.available_width())
        .height(height)
        .truncate()
        .show_ui(ui, |ui| {
            for (id, &name) in IDS.into_iter().zip(names) {
                let r = ui.selectable_value(&mut selected, id, name);
                if ui.clip_rect().contains(r.rect.center()) {
                    app.auto.add_response(&format!("soundpad.category.{id}"), &r, name);
                }
            }
        });
    app.auto.add_response("soundpad.category", &picker.response, shown);
    picker.response.on_hover_text(shown);
    (current != selected).then_some(selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_locale_has_a_name_for_each_filter() {
        for language in i18n::Language::ALL {
            let names = labels(language.code());
            assert_eq!(names.iter().collect::<std::collections::HashSet<_>>().len(), IDS.len());
            assert!(names.iter().all(|s| !s.is_empty()));
            if language != i18n::Language::En {
                assert_ne!(names, labels("en"));
            }
        }
    }
}
