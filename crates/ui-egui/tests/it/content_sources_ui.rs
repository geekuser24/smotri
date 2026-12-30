//! Exercise the real dock widgets without network calls, clipboard access or real sessions.
use egui_kittest::Harness;
use filmcraft_engine::{Session, settings::DownloaderPrefs};
use filmcraft_ui_egui::{FilmcraftApp, control::ControlRequest, dock::PanelKind, downloader as dl, inserts, soundpad};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc::channel},
};

#[derive(Default)]
struct Download(Option<dl::Event>);
impl dl::Host for Download {
    fn probe(&mut self, _: String, p: DownloaderPrefs, cookies: Option<Arc<str>>) -> Result<(), String> {
        assert_eq!(p.cookie_source, "none");
        assert!(cookies.unwrap().contains("fake_media_session"));
        self.0 = Some(dl::Event::Info(Ok(dl::MediaInfo {
            title: "Заставка из стрима".into(),
            heights: vec![720, 360],
            video: true,
            audio: true,
            duration: Some(12.),
        })));
        Ok(())
    }
    fn download(&mut self, _: String, quality: String, _: PathBuf, _: DownloaderPrefs, cookies: Option<Arc<str>>) -> Result<(), String> {
        assert!(cookies.unwrap().contains("fake_media_session"));
        assert_eq!(quality, "audio");
        self.0 = Some(dl::Event::Finished(Ok("Заставка.wav".into())));
        Ok(())
    }
    fn cancel(&mut self) {}
    fn poll(&mut self) -> Option<dl::Event> {
        self.0.take()
    }
}
#[derive(Default)]
struct Gifs(std::collections::VecDeque<inserts::Event>);
impl inserts::Host for Gifs {
    fn has_key(&self) -> bool {
        true
    }
    fn save_key(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn search(&mut self, _: &str, _: u32) -> Result<(), String> {
        let rows = ["Море", "Город", "Вечер"]
            .iter()
            .enumerate()
            .map(|(i, name)| inserts::Gif {
                title: name.to_string(),
                id: format!("demo{i}"),
                page: String::new(),
                download: String::new(),
                thumbnail: None,
                preview: Some("fixture".into()),
            })
            .collect();
        self.0.push_back(inserts::Event::Results(Ok((rows, false))));
        for (i, color) in [[12, 80, 120], [65, 57, 98], [170, 75, 35]].iter().enumerate() {
            let image = egui::ColorImage::filled([160, 90], egui::Color32::from_rgb(color[0], color[1], color[2]));
            self.0.push_back(inserts::Event::Thumbnail(format!("demo{i}"), Some(image)));
        }
        self.0.push_back(inserts::Event::SearchFinished);
        Ok(())
    }
    fn cancel_search(&mut self) {
        self.0.clear();
    }
    fn cancel_preview(&mut self) {}
    fn preview(&mut self, _: &inserts::Gif) -> Result<(), String> {
        self.0.push_back(inserts::Event::Preview(Ok(inserts::preview::decode(&fixture_gif()).unwrap())));
        Ok(())
    }
    fn download(&mut self, _: &inserts::Gif, folder: PathBuf) -> Result<(), String> {
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("animated.gif");
        std::fs::write(&file, fixture_gif()).unwrap();
        self.0.push_back(inserts::Event::Downloaded(Ok(file)));
        Ok(())
    }
    fn poll(&mut self) -> Option<inserts::Event> {
        self.0.pop_front()
    }
}

fn fixture_gif() -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut enc = image::codecs::gif::GifEncoder::new(&mut bytes);
        for n in [30u8, 140] {
            let rgba = image::RgbaImage::from_pixel(16, 9, image::Rgba([n, 90, 120, 255]));
            enc.encode_frame(image::Frame::from_parts(rgba, 0, 0, image::Delay::from_numer_denom_ms(100, 1))).unwrap();
        }
    }
    bytes
}

#[derive(Default)]
struct Unconfigured(Option<soundpad::Event>);
impl soundpad::Host for Unconfigured {
    fn configured(&self) -> bool {
        false
    }
    fn save_key(&mut self, _: &str) -> Result<(), String> {
        unreachable!()
    }
    fn search(&mut self, source: soundpad::Source, query: &str, page: u32, _: &[PathBuf], _: &[soundpad::Sound]) -> Result<(), String> {
        assert_eq!((source, query, page), (soundpad::Source::Smotri, "#impacts Удар", 1));
        self.0 = Some(soundpad::Event::Results(Ok((Vec::new(), false))));
        Ok(())
    }
    fn download(&mut self, _: &soundpad::Sound, _: PathBuf) -> Result<(), String> {
        unreachable!()
    }
    fn preview(&mut self, _: &soundpad::Sound) -> Result<(), String> {
        unreachable!()
    }
    fn stop(&mut self) {}
    fn poll(&mut self) -> Option<soundpad::Event> {
        self.0.take()
    }
}

#[test]
fn downloader_gif_and_sound_controls() {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    let temp = tempfile::tempdir().unwrap();
    session.path = Some(temp.path().join("test.fcproj").to_string_lossy().into_owned());
    session.prefs.inserts.add_to_timeline = true;
    session.prefs.general.interface_language = "ru".into();
    session.prefs.downloader.import_to_project = false;
    let (tx, rx) = channel();
    let mut app = FilmcraftApp::new(session).with_control(rx);
    app.downloader.host = Some(Box::new(Download::default()));
    app.hooks.clipboard_text = Some(Box::new(|| Some("Cookie: session=fake_media_session".into())));
    app.inserts.host = Some(Box::new(Gifs::default()));
    app.inserts.query = "Фоны".into();
    app.soundpad.query = "Удар".into();
    app.soundpad.results = ["Короткий удар", "Удар по металлу", "Удар мяча"]
        .iter()
        .enumerate()
        .map(|(i, title)| soundpad::Sound {
            id: i.to_string(),
            title: title.to_string(),
            url: String::new(),
            source: soundpad::Source::Smotri,
            credit: String::new(),
        })
        .collect();
    app.downloader.url = "https://video.example.org/stream".into();
    app.show_panel(PanelKind::Downloader);
    app.ui.keys.maximized = Some(PanelKind::Downloader);
    let snapshots = std::env::var_os("SMOTRI_CONTENT_SNAPSHOTS").map(PathBuf::from);
    let mut builder = Harness::builder().with_size(egui::vec2(920., 680.)).with_max_steps(2000);
    if snapshots.is_some() {
        builder = builder.wgpu();
    }
    let mut h = builder.build_eframe(move |_| app);
    let frames = |h: &mut Harness<'_, FilmcraftApp>, n: usize| {
        for _ in 0..n {
            let ctx = h.ctx.clone();
            let mut input = std::mem::take(h.input_mut());
            eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut input);
            *h.input_mut() = input;
            h.step();
        }
    };
    let click = |h: &mut Harness<'_, FilmcraftApp>, id: &str| {
        let (req, reply) = ControlRequest::new("ui.click", json!({"id":id}));
        tx.send(req).unwrap();
        for _ in 0..120 {
            frames(h, 1);
            if let Ok(resp) = reply.try_recv() {
                assert_eq!(resp["ok"], true, "{id} {resp}");
                frames(h, 6);
                return;
            }
        }
        panic!("no click on {id}");
    };
    let shot = |h: &mut Harness<'_, FilmcraftApp>, name: &str| {
        if let Some(dir) = &snapshots {
            std::fs::create_dir_all(dir).unwrap();
            frames(h, 6);
            h.render().unwrap().save(dir.join(format!("{name}.png"))).unwrap();
        }
    };
    frames(&mut h, 8);
    let left = h.state().auto.find("header.menu").unwrap().rect;
    let right = h.state().auto.find("header.jarvis").unwrap().rect;
    assert!(left[0] + left[2] < right[0]);
    click(&mut h, "header.menu");
    assert!(h.state().auto.find("menu.Window").is_some());
    click(&mut h, "header.menu");
    click(&mut h, "downloader.browser");
    click(&mut h, "downloader.browser.firefox");
    click(&mut h, "downloader.clearCookies");
    click(&mut h, "downloader.cookieHelp");
    click(&mut h, "downloader.pasteCookies");
    assert!(!h.state().downloader.inspect().to_string().contains("fake_media_session"));
    shot(&mut h, "cookies");
    click(&mut h, "downloader.cookieHelp");
    click(&mut h, "downloader.probe");
    assert_eq!(h.state().downloader.inspect()["quality"], "720");
    click(&mut h, "downloader.quality");
    click(&mut h, "downloader.quality.audio");
    click(&mut h, "downloader.start");
    assert_eq!(h.state().downloader.inspect()["file"], "Заставка.wav");
    shot(&mut h, "download");
    h.state_mut().show_panel(PanelKind::Inserts);
    h.state_mut().ui.keys.maximized = Some(PanelKind::Inserts);
    frames(&mut h, 6);
    click(&mut h, "inserts.search");
    click(&mut h, "inserts.preview.demo0");
    assert_eq!(h.state().inserts.inspect()["previewing"], true);
    click(&mut h, "inserts.preview.demo1");
    assert_eq!(h.state().inserts.inspect()["preview"], "demo1");
    shot(&mut h, "gifs");
    click(&mut h, "inserts.stop");
    assert!(h.state().inserts.inspect()["preview"].is_null());
    let video_count = |app: &FilmcraftApp| app.session.active_sequence().unwrap().video_tracks.iter().map(|t| t.items.len()).sum::<usize>();
    let original = video_count(h.state());
    let items = h.state().session.project.items.len();
    click(&mut h, "inserts.import.demo1");
    assert_eq!(h.state().session.project.items.len(), items + 1);
    assert_eq!(video_count(h.state()), original + 1);
    let id = h.state().session.state.source_item.unwrap();
    let item = h.state().session.project.item(id).unwrap();
    assert_eq!(item.duration(), filmcraft_time::Tick::from_seconds_f64(0.2));
    h.state_mut().session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(video_count(h.state()), original);
    h.state_mut().show_panel(PanelKind::SoundPad);
    h.state_mut().ui.keys.maximized = Some(PanelKind::SoundPad);
    frames(&mut h, 6);
    shot(&mut h, "sounds");
    h.state_mut().soundpad.host = Some(Box::new(Unconfigured::default()));
    click(&mut h, "soundpad.category");
    shot(&mut h, "categories");
    click(&mut h, "soundpad.category.impacts");
    assert_eq!(h.state().soundpad.inspect()["category"], "impacts");
    assert_eq!(h.state().soundpad.query, "Удар");
    click(&mut h, "soundpad.provider");
    click(&mut h, "soundpad.provider.myinstants");
    assert_eq!(h.state().soundpad.inspect()["source"], "myinstants");
    h.state_mut().soundpad.query = "Удар".into();
    assert!(h.state().auto.find("soundpad.category").is_none());
    assert_eq!(h.state().soundpad.inspect()["category"], "all");
    let (url_tx, url_rx) = channel();
    h.state_mut().hooks.open_url = Some(Box::new(move |url| {
        url_tx.send(url.to_string()).unwrap();
        Ok(())
    }));
    frames(&mut h, 6);
    shot(&mut h, "setup");
    click(&mut h, "soundpad.websiteSearch");
    assert_eq!(url_rx.try_recv().unwrap(), "https://www.myinstants.com/en/search/?name=%D0%A3%D0%B4%D0%B0%D1%80");
    click(&mut h, "soundpad.configure");
    frames(&mut h, 10);
    assert!(h.state().auto.find("soundpad.apiKey").is_some());
    click(&mut h, "soundpad.tokenHelp");
    assert_eq!(url_rx.try_recv().unwrap(), "https://www.myinstants.com/api/v1/?format=api");
    shot(&mut h, "settings");
    for id in ["settings.window", "settings.ok", "settings.cancel", "soundpad.tokenHelp"] {
        let [x, y, w, height] = h.state().auto.find(id).unwrap().rect;
        assert!(x >= 0. && y >= 0. && x + w <= 920. && y + height <= 680., "{id} {x} {y} {w} {height}");
    }
}

#[test]
fn downloader_settings_fit_the_minimum_desktop_window() {
    let mut app = FilmcraftApp::new(Session::default());
    app.session.prefs.general.interface_language = "ru".into();
    let mut harness = Harness::builder().with_size(egui::vec2(900., 560.)).with_max_steps(400).build_eframe(move |_| app);
    harness.step();
    let ctx = harness.ctx.clone();
    filmcraft_ui_egui::menus::invoke(harness.state_mut(), &ctx, "app.settings.downloader", json!({})).unwrap();
    for _ in 0..15 {
        harness.step();
    }
    for id in ["settings.window", "settings.ok", "settings.cancel", "settings.category.downloader", "settings.page"] {
        let [x, y, w, height] = harness.state().auto.find(id).unwrap_or_else(|| panic!("missing {id}")).rect;
        assert!(x >= 0. && y >= 0. && x + w <= 900. && y + height <= 560., "{id} {x} {y} {w} {height}");
    }
}
