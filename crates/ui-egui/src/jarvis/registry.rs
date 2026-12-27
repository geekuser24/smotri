//! Exact spoken button names. Only known commands enter the index. The speech
//! service never gets to supply an id, a widget coordinate or arbitrary parameters.
use super::{Intent, json, normalize};
use crate::{dock::PanelKind, i18n::Language, menus};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[path = "phrases.rs"]
mod phrases;

/// Unlike the small hand-written grammar, registry phrases never use typo matching.
pub(in crate::jarvis) fn button_name(s: &str) -> Option<&str> {
    [
        "команда ",
        "выполни команду ",
        "нажми на кнопку ",
        "нажми кнопку ",
        "нажми на ",
        "нажми ",
        "кнопка ",
        "выбери пункт ",
        "command ",
        "run command ",
        "press the button ",
        "press button ",
        "press ",
        "click the button ",
        "click on ",
        "click ",
        "button ",
        "натисни кнопку ",
        "натисни ",
        "comando ",
        "pulsa ",
        "presiona ",
        "clique em ",
        "pressione ",
        "commande ",
        "clique sur ",
        "befehl ",
        "drücke ",
        "klicke auf ",
        "premi ",
        "perintah ",
        "tekan ",
        "コマンド ",
        "命令 ",
        "点击 ",
        "명령 ",
    ]
    .iter()
    .find_map(|p| s.strip_prefix(p))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Action {
    id: &'static str,
    panel: Option<PanelKind>,
}
impl Action {
    fn new(id: &'static str) -> Self {
        Self { id, panel: None }
    }

    fn intent(self) -> Intent {
        let params = match self.panel {
            Some(panel) => json!({"panel":panel.id()}),
            None => json!({}),
        };
        Intent::new(self.id, params)
    }
}

pub(in crate::jarvis) struct Entry {
    pub id: &'static str,
    pub phrases: Vec<String>,
    pub search_id: String,
    examples: BTreeMap<&'static str, String>,
}
impl Entry {
    pub fn preferred(&self, lang: Language) -> Option<&String> {
        self.examples.get(lang.code()).or_else(|| self.examples.get(Language::En.code()))
    }
}

#[derive(Default)]
pub(in crate::jarvis) struct Catalog {
    // None marks an ambiguous spoken form. Keep it in the map so the recognizer
    // refuses the phrase instead of falling back to an approximate match.
    by_phrase: BTreeMap<String, Option<Action>>,
    examples: BTreeMap<&'static str, BTreeMap<&'static str, String>>,
    pub entries: Vec<Entry>,
    pub phrase_count: usize,
}

impl Catalog {
    fn add(&mut self, phrase: &str, action: Action) {
        let phrase = normalize(phrase);
        if phrase.is_empty()
            || phrase.split_whitespace().count() > 30
            || phrase.split_whitespace().any(|w| {
                matches!(
                    w,
                    "не" | "нет"
                        | "not"
                        | "dont"
                        | "don't"
                        | "never"
                        | "нельзя"
                        | "отмена"
                        | "пожалуйста"
                        | "please"
                        | "давай"
                        | "ну"
                        | "ка"
                )
            })
        {
            return;
        }
        self.by_phrase
            .entry(phrase)
            .and_modify(|previous| {
                if *previous != Some(action) {
                    *previous = None;
                }
            })
            .or_insert(Some(action));
    }

    // Keep a localized example while the originating language is known. A
    // short word in Latin script may be German, English, Spanish or Indonesian.
    fn example(&mut self, lang: Language, phrase: &str, action: Action) {
        self.add(phrase, action);
        self.examples.entry(action.id).or_default().insert(lang.code(), normalize(phrase));
    }

    fn button(&mut self, id: &'static str, label: &str, menu: &[&str]) {
        let action = Action::new(id);
        // Keep panel-only operations scoped. “Delete” and “Rename” alone retain
        // their ordinary clip semantics, never transcript or project semantics.
        let scope = match id {
            "project.delete" | "projectPanel.rename" => Some("Project"),
            "source.close" | "source.closeAll" => Some("Source"),
            "textPanel.delete" | "textPanel.rippleDelete" => Some("Text"),
            "mode.import" | "mode.edit" => Some("Mode"),
            "file.newProject" => Some("New"),
            _ => None,
        };
        for lang in Language::ALL {
            // Keep RU/EN menu paths where an individual RU label falls back.
            if !matches!(lang, Language::En | Language::Ru) && !lang.has(label) {
                continue;
            }
            let name = lang.tr(label);
            if let Some(scope) = scope {
                self.example(lang, &format!("{} {name}", lang.tr(scope)), action);
            } else {
                self.example(lang, name, action);
            }
            if !menu.is_empty() {
                let path = menu.iter().copied().chain(std::iter::once(label)).map(|s| lang.tr(s)).collect::<Vec<_>>();
                self.example(lang, &path.join(" "), action);
                if matches!(lang, Language::Ja | Language::ZhCn) {
                    self.add(&path.concat(), action);
                }
            }
            // Some catalogs use the same label and menu path for Copy and Duplicate.
            // Keep both ambiguous forms blocked and offer a precise localized phrase.
            if matches!(id, "edit.copy" | "edit.duplicate") && lang.tr("Copy") == lang.tr("Duplicate") {
                let object = lang.tr(if id == "edit.copy" { "Clip" } else { "Project" });
                self.example(lang, &format!("{name} {object}"), action);
                if matches!(lang, Language::Ja | Language::ZhCn) {
                    self.add(&format!("{name}{object}"), action);
                }
            }
            if lang != Language::En && !lang.has(label) {
                continue;
            }
            let forms: &[&str] = if id.starts_with("tool.") {
                match lang {
                    Language::En => &["choose", "use", "select", "switch to", "use the", "switch to the", "choose the", "select the"],
                    Language::Ru => &["выбери", "включи", "переключись на", "возьми"],
                    Language::Uk => &["вибери"],
                    Language::Es => &["selecciona la", "usa la"],
                    Language::Fr => &["sélectionne", "choisis"],
                    Language::De => &["wähle"],
                    Language::PtBr => &["selecione a"],
                    Language::It => &["seleziona"],
                    Language::Id => &["pilih"],
                    _ => &[],
                }
            } else if id.starts_with("app.settings.") {
                match lang {
                    Language::En => &["open settings", "open preferences", "settings", "preferences"],
                    Language::Ru => &["открой настройки", "настройки", "параметры"],
                    _ => &[],
                }
            } else if id.starts_with("window.workspace.")
                && !matches!(id, "window.workspace.saveChanges" | "window.workspace.reset" | "window.workspace.saveAs" | "window.workspace.edit")
            {
                match lang {
                    Language::En => &["switch to workspace", "open workspace", "workspace"],
                    Language::Ru => &["открой рабочую область", "переключись на рабочую область", "рабочая область"],
                    _ => &[],
                }
            } else {
                &[]
            };
            for prefix in forms {
                self.add(&format!("{prefix} {name}"), action);
            }
        }
        if let Some(n) = id.strip_prefix("multicam.selectCamera") {
            self.add(&format!("выбери камеру {n}"), action);
            self.add(&format!("камера {n}"), action);
            self.add(&format!("camera {n}"), action);
            self.add(&format!("switch to camera {n}"), action);
        } else if let Some(n) = id.strip_prefix("multicam.cutToCamera") {
            self.add(&format!("склейка на камеру {n}"), action);
            self.add(&format!("переключись со склейкой на камеру {n}"), action);
        }
    }

    fn panel(&mut self, panel: PanelKind) {
        let (id, names) = phrases::panel_names(panel);
        let show = Action::new(id);
        let close = Action { id: "window.closePanel", panel: Some(panel) };
        let dock = Action { id: "window.dockPanel", panel: Some(panel) };
        let float = Action { id: "window.floatPanel", panel: Some(panel) };
        for lang in Language::ALL {
            let name = lang.tr(panel.title());
            self.example(lang, &format!("{} {name}", lang.tr("Window")), show);
            match lang {
                Language::En => {
                    for prefix in ["show", "show panel", "open panel", "focus panel"] {
                        self.add(&format!("{prefix} {name}"), show);
                    }
                    // “Open Project” is File > Open Project, not the Project panel.
                    if panel != PanelKind::Project {
                        self.add(&format!("open {name}"), show);
                    }
                    for (word, action) in [("show", show), ("open", show), ("close", close), ("hide", close), ("dock", dock), ("undock", float)] {
                        self.add(&format!("{word} {name} panel"), action);
                        self.add(&format!("{word} the {name} panel"), action);
                    }
                }
                Language::Ru => {
                    for label in names.iter().copied().chain([name]) {
                        for prefix in ["покажи панель", "открой панель", "перейди на панель", "панель"] {
                            self.add(&format!("{prefix} {label}"), show);
                        }
                        for (word, action) in [("скрой", close), ("закрой", close), ("закрепи", dock), ("открепи", float)] {
                            self.add(&format!("{word} панель {label}"), action);
                        }
                    }
                    for label in names {
                        self.add(&format!("покажи {label}"), show);
                        if panel != PanelKind::Project {
                            self.add(&format!("открой {label}"), show);
                        }
                    }
                }
                Language::Ja => {
                    self.add(&format!("{name}パネルを開いて"), show);
                }
                Language::ZhCn => {
                    self.add(&format!("打开{name}面板"), show);
                }
                Language::Ko => {
                    self.add(&format!("{name} 패널 열기"), show);
                }
                _ => {
                    let (open, hide) = match lang {
                        Language::Es => ("abre el panel", "cierra el panel"),
                        Language::PtBr => ("abra o painel", "feche o painel"),
                        Language::Fr => ("ouvre le panneau", "ferme le panneau"),
                        Language::De => ("öffne das panel", "schließe das panel"),
                        Language::Uk => ("відкрий панель", "закрий панель"),
                        Language::Id => ("buka panel", "tutup panel"),
                        Language::It => ("apri il pannello", "chiudi il pannello"),
                        _ => continue,
                    };
                    self.add(&format!("{open} {name}"), show);
                    self.add(&format!("{hide} {name}"), close);
                }
            }
        }
    }

    fn build() -> Self {
        let mut catalog = Self::default();
        for c in filmcraft_engine::command_specs() {
            if !c.menu.is_empty() || (c.params == "{}" && (c.shortcut.is_some() || keyboard_button(c.id))) || extra_engine_button(c.id) {
                catalog.button(c.id, c.label, c.menu);
            }
        }
        for c in menus::UI_COMMANDS {
            if !c.menu.is_empty() || c.shortcut.is_some() || extra_ui_button(c.id) {
                catalog.button(c.id, c.label, c.menu);
            }
        }
        // Panel-scoped bindings have no global key. They still run through
        // panels::keyboard::route, with the same selection and focus checks.
        for c in crate::panels::keyboard::COMMANDS {
            catalog.button(c.id, c.label, c.menu);
        }
        for panel in PanelKind::ALL {
            catalog.panel(panel);
        }
        // Preserve the explicit menu path where a colloquial alias has a
        // different meaning, e.g. “edit” (rhythmic editing) vs. “mode edit”.
        for &(id, forms) in super::COMMANDS {
            for s in forms {
                let phrase = normalize(s);
                let lang = if phrase.is_ascii() { Language::En } else { Language::Ru };
                catalog.examples.entry(id).or_default().entry(lang.code()).or_insert_with(|| phrase.clone());
                catalog.by_phrase.entry(phrase).or_insert(Some(Action::new(id)));
            }
        }
        for &(id, forms) in phrases::ALIASES {
            for s in forms {
                catalog.add(s, Action::new(id));
            }
        }
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for (phrase, action) in &catalog.by_phrase {
            if let Some(action) = action {
                groups.entry(action.id).or_default().push(phrase.clone());
                catalog.phrase_count += 1;
            }
        }
        catalog.entries = groups
            .into_iter()
            .map(|(id, phrases)| {
                let mut examples = catalog.examples.remove(id).unwrap_or_default();
                examples.retain(|_, phrase| phrases.contains(phrase));
                Entry { id, search_id: normalize(id), phrases, examples }
            })
            .collect();
        catalog
    }
}

// These commands have no menu path or global key. Only include buttons that accept
// an empty object in the editor. In particular a command being journalled is not
// sufficient: discarding recovery files, resetting preferences, clearing Undo history,
// and parameter-only control APIs must never become voice shortcuts by accident.
fn keyboard_button(id: &str) -> bool {
    id.starts_with("timeline.nudge")
        || id.starts_with("timeline.slip")
        || id.starts_with("timeline.slide")
        || id.starts_with("timeline.toggleTarget")
        || id.starts_with("clip.nudgeVolume")
        || id.starts_with("graphics.nudge")
}
fn extra_engine_button(id: &str) -> bool {
    id.strip_prefix("multicam.selectCamera")
        .or_else(|| id.strip_prefix("multicam.cutToCamera"))
        .is_some_and(|n| matches!(n, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
        || matches!(
            id,
            "timeline.moveVideoTargetsUp"
                | "timeline.moveVideoTargetsDown"
                | "timeline.moveAudioTargetsUp"
                | "timeline.moveAudioTargetsDown"
                | "timeline.toggleMuteTargetedAudio"
                | "timeline.toggleSoloTargetedAudio"
                | "timeline.toggleOutputTargetedVideo"
                | "file.autoSaveNow"
                | "source.open"
                | "source.close"
                | "source.closeAll"
                | "trim.clear"
                | "trim.cancelDynamic"
                | "effects.copy"
                | "clip.revealInProject"
                | "project.deselectAll"
                | "project.delete"
                | "sequence.revealInProject"
                | "sequence.close"
                | "sequence.closeOthers"
                | "sequence.removeTransition"
                | "sequence.nestSequences"
                | "sequence.workAreaBar"
                | "export.queue.stop"
                | "media.refreshChanged"
                | "multicam.nextPage"
                | "multicam.prevPage"
                | "multicam.audioFollowsVideo"
                | "multicam.showPreviewMonitor"
                | "multicam.autoAdjustQuality"
                | "multicam.transmitView"
                | "multicam.selectionTopDown"
                | "voice.autoEdit"
        )
}

fn extra_ui_button(id: &str) -> bool {
    matches!(
        id,
        "source.playback.toggle"
            | "source.playback.play"
            | "source.playback.stop"
            | "playback.slowForward"
            | "playback.slowReverse"
            | "playback.playAround"
            | "playback.loop"
            | "graphs.open"
            | "graphs.apply"
            | "window.dockPanel"
            | "window.floatPanel"
            | "window.closePanel"
            | "multicam.editCamerasDialog"
            | "voiceover.recordToggle"
            | "voiceover.settingsDialog"
            | "view.compare.setReference"
            | "tool.remix"
            | "tool.verticalType"
            | "mode.import"
            | "mode.edit"
            | "soundpad.stop"
            | "downloader.probe"
            | "downloader.download"
            | "downloader.cancel"
            | "downloader.import"
            | "downloader.reveal"
    )
}

pub(in crate::jarvis) fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(Catalog::build)
}

pub(super) fn lookup(s: &str) -> Option<Option<Intent>> {
    catalog().by_phrase.get(s).map(|action| action.map(Action::intent))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jarvis::grammar::{command, parse};

    #[test]
    fn each_explicit_button_resolves_or_rejects_all_collisions() {
        let c = catalog();
        let mut verified = 0;
        for (phrase, action) in &c.by_phrase {
            assert_eq!(parse(&format!("command {phrase}")), action.map(Action::intent), "{phrase}");
            if action.is_some() {
                verified += 1;
            }
        }
        assert_eq!(verified, c.phrase_count);
        assert!(verified > 4000);
        assert!(c.entries.len() > 500);
        println!("{} voice actions, {verified} unique exact phrases, {} collisions rejected", c.entries.len(), c.by_phrase.len() - verified);
    }

    #[test]
    fn every_panel_and_keyboard_button_has_a_spoken_route() {
        for p in PanelKind::ALL {
            let (id, _) = phrases::panel_names(p);
            assert_eq!(id.strip_prefix("window.panel.").and_then(PanelKind::from_name), Some(p));
            assert_eq!(command(&format!("open the {} panel", p.title())), Some(id));
            for (verb, id) in [("close", "window.closePanel"), ("dock", "window.dockPanel"), ("undock", "window.floatPanel")] {
                assert_eq!(parse(&format!("{verb} the {} panel", p.title())), Some(Action { id, panel: Some(p) }.intent()));
            }
        }
        for c in crate::panels::keyboard::COMMANDS {
            assert!(catalog().entries.iter().any(|e| e.id == c.id), "{}", c.id);
        }
        for (id, _) in phrases::ALIASES {
            assert!(
                id.starts_with("jarvis.")
                    || filmcraft_engine::find_command(id).is_some()
                    || menus::UI_COMMANDS.iter().chain(crate::panels::keyboard::COMMANDS).any(|c| c.id == *id),
                "{id}"
            );
        }
    }

    #[test]
    fn button_speech_works_independently_of_the_current_interface_language() {
        for lang in Language::ALL {
            // Copy and Duplicate share the same short label in some locales.
            // Ambiguous labels require a menu path, never guess which one was meant.
            let expected = if lang.tr("Copy") == lang.tr("Duplicate") { None } else { Some("edit.copy") };
            assert_eq!(command(&format!("command {}", lang.tr("Copy"))), expected, "{}", lang.code());
            let e = catalog().entries.iter().find(|e| e.id == "edit.copy").unwrap();
            let phrase = e.preferred(lang).unwrap();
            assert!(phrase.contains(&normalize(lang.tr("Copy"))), "{phrase}");
            assert_eq!(command(&format!("command {phrase}")), Some("edit.copy"));
        }
        for (phrase, id) in [
            ("нажми кнопку развернуть все дорожки", "timeline.expandAllTracks"),
            ("press increase video tracks height", "timeline.increaseVideoHeight"),
            ("choose the razor tool", "tool.razor"),
            ("команда правка копировать", "edit.copy"),
            ("switch to camera 3", "multicam.selectCamera3"),
            ("выбери камеру 2", "multicam.selectCamera2"),
            ("open project", "file.open"),
            ("open the project panel", "window.panel.project"),
            ("команда текст удалить", "textPanel.delete"),
            ("натисни копіювати", "edit.copy"),
            ("guarda el proyecto", "file.save"),
            ("ajoute un marqueur", "markers.add"),
            ("nächstes bild", "playhead.stepForward"),
            ("divida o clipe", "sequence.addEdit"),
            ("incolla la clip", "edit.paste"),
            ("putar video", "jarvis.play"),
            ("クリップを分割", "sequence.addEdit"),
            ("播放视频", "jarvis.play"),
            ("실행 취소", "edit.undo"),
        ] {
            assert_eq!(command(phrase), Some(id), "{phrase}");
        }
    }

    #[test]
    fn hostile_dangerous_or_ambiguous_names_do_not_fall_back_to_one_command() {
        for s in [
            "command full",
            "нажми 1/2",
            "command 1/4",
            "press copy then delete",
            "нажми удали и сохрани",
            "press dont delete",
            "не нажимай удалить",
            "do not press delete",
            "no copies el clip",
            "ne copie pas le clip",
            "command discard unsaved changes",
            "press reset preferences",
            "command clear history",
            "command set playhead",
            "command dock action",
            "press select camera 0",
            "camera -1",
            "камера 9999",
            "camera 1 and 2",
            "проeкт",
            "проект",
            "project",
            "command project",
            "press file.newProject",
            "press ???",
        ] {
            assert!(parse(s).is_none(), "{s}");
        }
        assert!(parse(&format!("press copy{}do not", " ".repeat(600))).is_none());
    }
}
