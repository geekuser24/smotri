//! All quick access controls apply to this link. Saved defaults stay in Preferences.
use super::{
    FilmcraftApp,
    access::{self, Access, BROWSERS},
    command, i18n, quality_label, valid_url,
};
use crate::theme::Tokens;
use egui::{Align, Button, Color32, Frame, Layout, Rect, RichText, Ui, UiBuilder, vec2};
use serde_json::json;

fn l(ru: &'static str, en: &'static str) -> &'static str {
    if i18n::current() == i18n::Language::Ru { ru } else { en }
}
fn card(t: Tokens) -> Frame {
    Frame::new().inner_margin(9).corner_radius(6).fill(t.control_surface).stroke(egui::Stroke::new(1., t.field_border))
}

fn button(app: &mut FilmcraftApp, ui: &mut Ui, id: &str, label: &str, on: bool, primary: bool) -> bool {
    let b = if primary { Button::new(RichText::new(label).strong().color(Color32::WHITE)).fill(app.tokens.accent) } else { Button::new(label) };
    let size = vec2(ui.available_width().max(1.), if primary { 29. } else { 25. });
    let r = ui.allocate_ui_with_layout(size, Layout::centered_and_justified(egui::Direction::TopDown), |ui| ui.add_enabled(on, b.truncate())).inner;
    app.auto.add_response(id, &r, label);
    r.on_hover_text(label).clicked()
}

fn run(app: &mut FilmcraftApp, id: &str) {
    let (cmd, p) = if id == "downloader.timeline" { ("downloader.import", json!({"timeline":true})) } else { (id, json!({})) };
    if let Err(e) = command(app, cmd, p) {
        app.downloader.status = i18n::t(&e).into();
    }
}

fn instructions(ui: &mut Ui) {
    for s in [
        l(
            "1. Вставь ссылку. Для доступа через браузер войди на сайт и выбери этот браузер в списке. Подтверди системный запрос, если он появится.",
            "1. Paste the link. Sign in to the site in your browser and choose that browser here. Respond to the system prompt if it appears.",
        ),
        l(
            "2. Если у тебя уже есть свои cookies, скопируй текст cookies.txt в формате Netscape или одну строку Cookie для этого сайта. Нажми «Вставить cookies» рядом со ссылкой HTTPS.",
            "2. If you already have your own cookies, copy Netscape cookies.txt content or a single Cookie header for this site. Click Paste cookies for the HTTPS link.",
        ),
        l(
            "3. Нажми «Проверить ссылку» или «Скачать». Вставленные cookies действуют до смены ссылки или успешной загрузки. Никому их не отправляй.",
            "3. Click Check link or Download. Pasted cookies expire here when you change the link or finish downloading. Do not share them.",
        ),
    ] {
        ui.add(egui::Label::new(RichText::new(s).small()).wrap());
    }
}

fn access_row(app: &mut FilmcraftApp, ui: &mut Ui) {
    let busy = app.downloader.busy;
    let default = &app.session.prefs.downloader.cookie_source;
    let current = match &app.downloader.access {
        Some(Access::Pasted(_)) => l("Из буфера", "Clipboard"),
        Some(Access::Browser(id)) => BROWSERS.iter().find(|(k, _)| k == id).map_or("—", |p| p.1),
        Some(Access::Off) => i18n::t("No cookies"),
        None => {
            BROWSERS.iter().find(|(k, _)| *k == default).map_or_else(|| if default == "file" { l("Из файла", "File") } else { i18n::t("No cookies") }, |p| p.1)
        }
    };
    let current = current.to_string();
    let show = if current == i18n::t("No cookies") { current.clone() } else { format!("Cookies · {current}") };
    ui.horizontal(|ui| {
        let width = (ui.available_width() - ui.spacing().item_spacing.x - 26.).max(1.);
        ui.add_sized(vec2(width, 25.), egui::Label::new(RichText::new(show).strong()).truncate());
        let r = ui.add_sized(vec2(26., 25.), Button::new("?").selected(app.downloader.help));
        app.auto.add_response("downloader.cookieHelp", &r, "Cookies help");
        if r.on_hover_text(l("Как подключить cookies", "How to use cookies")).clicked() {
            app.downloader.help = !app.downloader.help;
        }
    });
    let mut changed = None;
    let mut paste = false;
    let mut browser = |ui: &mut Ui, app: &mut FilmcraftApp| {
        let text = l("Из браузера…", "From browser…");
        let r = ui
            .add_enabled_ui(!busy, |ui| {
                egui::ComboBox::from_id_salt("browser")
                    .selected_text(text)
                    .width(ui.available_width().max(1.))
                    .truncate()
                    .show_ui(ui, |ui| {
                        for &(id, name) in BROWSERS {
                            if id == "safari" && !cfg!(target_os = "macos") {
                                continue;
                            }
                            let r = ui.selectable_label(current == name, name);
                            app.auto.add_response(&format!("downloader.browser.{id}"), &r, name);
                            if r.clicked() {
                                changed = Some(Access::Browser(id));
                            }
                        }
                    })
                    .response
            })
            .inner;
        app.auto.add_response("downloader.browser", &r, text);
        r.on_hover_text(l("Использовать вход в браузере для этой ссылки", "Use your browser session for this link"));
    };
    let paste_label = l("Вставить cookies", "Paste cookies");
    if ui.available_width() >= 295. {
        ui.columns(2, |cols| {
            if let [left, right] = cols {
                browser(left, app);
                paste = button(app, right, "downloader.pasteCookies", paste_label, !busy, false);
            }
        });
    } else {
        browser(ui, app);
        paste = button(app, ui, "downloader.pasteCookies", paste_label, !busy, false);
    }
    if paste {
        if let Err(e) = access::paste(app) {
            app.downloader.status = e;
        }
    } else if let Some(new) = changed {
        app.downloader.drop_check();
        app.downloader.access = Some(new);
        app.downloader.status = l("Браузер выбран. Cookies загрузятся при запросе.", "Browser selected. Cookies will be read on request.").into();
    }
    if (app.downloader.access.is_none() && app.session.prefs.downloader.cookie_source != "none")
        || matches!(app.downloader.access, Some(Access::Pasted(_) | Access::Browser(_)))
    {
        if button(app, ui, "downloader.clearCookies", l("Отключить для ссылки", "Disable for this link"), !busy, false) {
            app.downloader.drop_check();
            app.downloader.access = Some(Access::Off);
        }
    } else if app.downloader.access.is_some()
        && app.session.prefs.downloader.cookie_source != "none"
        && button(app, ui, "downloader.defaultCookies", l("Вернуть из настроек", "Restore from Settings"), !busy, false)
    {
        app.downloader.drop_check();
        app.downloader.access = None;
    }
    if app.downloader.help {
        instructions(ui);
    }
}

fn format(app: &mut FilmcraftApp, ui: &mut Ui) {
    let Some(info) = &app.downloader.info else {
        return;
    };
    ui.vertical_centered(|ui| {
        ui.add(egui::Label::new(RichText::new(&info.title).strong()).truncate()).on_hover_text(&info.title);
    });
    let quality = &mut app.downloader.quality;
    let combo = egui::ComboBox::from_id_salt("downloader.quality")
        .selected_text(quality_label(quality))
        .width(ui.available_width().max(1.))
        .truncate()
        .show_ui(ui, |ui| {
            let mut option = |value: String| {
                let label = quality_label(&value);
                let id = format!("downloader.quality.{value}");
                let r = ui.selectable_value(quality, value, &label);
                app.auto.add_response(&id, &r, &label);
            };
            if info.video {
                option("best".into());
                for h in &info.heights {
                    option(h.to_string());
                }
            }
            if info.audio {
                option("audio".into());
            }
        });
    app.auto.add_response("downloader.quality", &combo.response, "Download quality");
    let title = if quality == "audio" { l("Скачать WAV", "Download WAV") } else { l("Скачать MP4", "Download MP4") };
    if button(app, ui, "downloader.start", title, true, true) {
        run(app, "downloader.download");
    }
}

fn content(app: &mut FilmcraftApp, ui: &mut Ui) {
    let busy = app.downloader.busy;
    let tokens = app.tokens;
    card(tokens).show(ui, |ui| {
        ui.set_width(ui.available_width().max(1.));
        let width = ui.available_width();
        if width >= 230. {
            ui.horizontal(|ui| {
                ui.add_sized(vec2((width - 108.).max(1.), 25.), egui::Label::new(RichText::new(l("Ссылка", "Link")).strong()).truncate().halign(Align::Min));
                if button(app, ui, "downloader.settings", i18n::t("Settings"), true, false) {
                    let _ = crate::panels::settings::open(app, "downloader");
                }
            });
        } else if button(app, ui, "downloader.settings", i18n::t("Settings"), true, false) {
            let _ = crate::panels::settings::open(app, "downloader");
        }
        let mut url = app.downloader.url.clone();
        let r = ui.add_enabled(
            !busy,
            egui::TextEdit::singleline(&mut url).hint_text(i18n::t("Paste a video link…")).char_limit(8192).desired_width(ui.available_width()).clip_text(true),
        );
        app.auto.add_response("downloader.url", &r, "Video URL");
        if r.changed() {
            app.downloader.change_link(url);
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if busy {
            ui.add(egui::ProgressBar::new(app.downloader.progress).show_percentage().animate(true));
            if button(app, ui, "downloader.cancel", i18n::t("Cancel"), !app.downloader.cancelling, false) {
                run(app, "downloader.cancel");
            }
        } else if app.downloader.info.is_some() {
            format(app, ui);
        } else {
            let label = if app.session.prefs.downloader.ask_quality { l("Проверить ссылку", "Check link") } else { i18n::t("Download") };
            let valid = valid_url(app.downloader.url.trim());
            if button(app, ui, "downloader.probe", label, valid, true) || enter {
                run(app, "downloader.probe");
            }
            if !valid && !app.downloader.url.trim().is_empty() {
                ui.small(i18n::t("Enter an HTTP or HTTPS video link"));
            }
        }
        if !app.downloader.status.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add(egui::Label::new(i18n::t(&app.downloader.status)).wrap());
            });
        }
    });
    card(tokens).show(ui, |ui| {
        ui.set_width(ui.available_width().max(1.));
        access_row(app, ui);
    });
    if let Some(path) = &app.downloader.last_file {
        let path = path.clone();
        card(tokens).show(ui, |ui| {
            ui.set_width(ui.available_width().max(1.));
            ui.vertical_centered(|ui| {
                ui.small(l("Последняя загрузка", "Latest download"));
                ui.add(egui::Label::new(path.file_name().unwrap_or_default().to_string_lossy()).truncate()).on_hover_text(path.to_string_lossy());
            });
            let actions = [("downloader.import", "Import into Project"), ("downloader.timeline", "Add to timeline"), ("downloader.reveal", "Show in folder")];
            let mut action = None;
            let mut add = |app: &mut FilmcraftApp, ui: &mut Ui, (id, label): (&'static str, &'static str)| {
                if button(app, ui, id, i18n::t(label), !busy, false) {
                    action = Some(id);
                }
            };
            if ui.available_width() >= 412. {
                ui.columns(3, |cols| {
                    for (col, entry) in cols.iter_mut().zip(actions) {
                        add(app, col, entry);
                    }
                });
            } else {
                for entry in actions {
                    add(app, ui, entry);
                }
            }
            if let Some(id) = action {
                run(app, id);
            }
        });
    }
}
pub fn show(app: &mut FilmcraftApp, ui: &mut Ui, rect: Rect) {
    let rect = rect.shrink(8.);
    if !rect.is_finite() || rect.width() < 80. || rect.height() < 10. {
        return;
    }
    let mut ui = ui.new_child(UiBuilder::new().id_salt("downloader.panel").max_rect(rect).layout(Layout::top_down(Align::Min)));
    ui.shrink_clip_rect(rect);
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
    ui.spacing_mut().item_spacing = vec2(6., 6.);
    ui.spacing_mut().interact_size.y = 25.;
    egui::ScrollArea::vertical().auto_shrink([false, false]).min_scrolled_height(0.).show(&mut ui, |ui| {
        let width = ui.available_width().clamp(1., 610.);
        let left = ui.max_rect().center().x - width / 2.;
        let inner = Rect::from_min_size(egui::pos2(left, ui.cursor().min.y), vec2(width, ui.available_height()));
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.set_width(width);
            content(app, ui);
        });
    });
}

pub fn settings_help(app: &mut FilmcraftApp, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        for (id, label, cookie) in [("downloader.pickFolder", "Choose folder…", false), ("downloader.pickCookies", "Choose cookies file…", true)] {
            let r = ui.button(i18n::t(label));
            app.auto.add(id, r.rect, label);
            if r.clicked() {
                let dialog = if cookie {
                    crate::native_dialogs::FileDialog::open_file("Netscape cookies", &["txt"])
                } else {
                    crate::native_dialogs::FileDialog::Folder { at: None }
                };
                app.pick_ui(dialog, move |app, paths| {
                    if let Some(path) = paths.first()
                        && let Some(draft) = app.ui.settings.as_mut()
                    {
                        if let Some(slot) = draft.values.pointer_mut(if cookie { "/downloader/cookieFile" } else { "/downloader/folder" }) {
                            *slot = json!(path);
                        }
                        if let Some(slot) = draft.values.pointer_mut(if cookie { "/downloader/cookieSource" } else { "/downloader/besideProject" }) {
                            *slot = if cookie { json!("file") } else { json!(false) };
                        }
                    }
                });
            }
        }
        let r = ui.button(i18n::t("Sign in to YouTube in browser"));
        app.auto.add("downloader.signIn", r.rect, "Sign in to YouTube in browser");
        if r.clicked() {
            crate::links::open(app, ui.ctx(), "https://accounts.google.com/ServiceLogin?service=youtube");
        }
    });
    ui.label(i18n::t(
        "Sign in using your browser, then select that browser above. Smotri does not ask for your password. Cookies are read again for each request.",
    ));
    ui.label(i18n::t("Until the project is saved, downloads use the chosen folder or Smotri's Downloads folder."));
    ui.label(l(
        "В самой панели загрузчика можно вставить cookies для одной ссылки и открыть подсказку «?».",
        "Paste cookies for a single link in the Downloader panel. Select ? for instructions.",
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_and_wide_docks_keep_controls_inside() {
        let mut app = FilmcraftApp::new(filmcraft_engine::Session::default());
        let ctx = egui::Context::default();
        crate::theme::install(&ctx, &app.tokens);
        let old = i18n::current();
        for lang in [i18n::Language::En, i18n::Language::Ru] {
            i18n::set_current(lang);
            for width in [138., 195., 245., 337., 450., 880.] {
                for mode in 0..3 {
                    app.downloader.info = (mode == 1).then(|| super::super::MediaInfo {
                        title: "a".repeat(240),
                        video: true,
                        audio: true,
                        heights: vec![720],
                        duration: Some(102.),
                    });
                    app.downloader.last_file = (mode == 1).then(|| std::path::PathBuf::from("a".repeat(234)));
                    app.downloader.busy = mode == 2;
                    app.downloader.url = "https://video.example.com/watch".into();
                    app.downloader.help = mode == 0;
                    let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 500.));
                    app.auto.elements.clear();
                    ctx.run_ui(egui::RawInput::default(), |ui| show(&mut app, ui, rect)).textures_delta.clear();
                    for id in [
                        "downloader.browser",
                        "downloader.url",
                        "downloader.cookieHelp",
                        "downloader.pasteCookies",
                        match mode {
                            1 => "downloader.start",
                            2 => "downloader.cancel",
                            _ => "downloader.probe",
                        },
                    ] {
                        assert!(app.auto.elements.iter().any(|e| e.id == id), "{id}");
                    }
                    for e in &app.auto.elements {
                        let [x, _, w, _] = e.rect;
                        assert!(x >= 0. && w > 0. && x + w <= width + 0.5, "{lang:?} {width} {mode} {} {:?}", e.id, e.rect);
                    }
                }
            }
        }
        i18n::set_current(old);
    }
}
