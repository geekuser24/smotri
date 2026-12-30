//! Exercise the real panel, including the bridge between review, style and the
//! editable project. Optional screenshots are rendered offscreen for layout QA.
use egui_kittest::Harness;
use filmcraft_engine::Session;
use filmcraft_project::{Transcript, Word};
use filmcraft_time::Tick;
use filmcraft_ui_egui::{FilmcraftApp, control::ControlRequest, dock::PanelKind};
use serde_json::json;
use std::sync::{Arc, mpsc::channel};

#[test]
fn stream_trio_from_review_is_one_edit() {
    let mut session = Session::default();
    session.execute("file.openDemoProject", json!({})).unwrap();
    session.prefs.general.interface_language = "ru".into();
    let before = session.project.clone();
    let speech = ["Получится ли с первой попытки?", "Смотрим на результат.", "Получилось!"];
    let mut transcript = Transcript::default();
    for (n, line) in speech.iter().enumerate() {
        for (i, w) in line.split_whitespace().enumerate() {
            let start = Tick::from_units(300 + n as i64 * 3200 + i as i64 * 500, 1000);
            transcript.words.push(Word::new(w, start, start + Tick::from_units(420, 1000)));
        }
    }
    session.transcriber = Some(Arc::new(filmcraft_speech::FixedTranscriber { id: "local-fixture".into(), transcript }));
    let (tx, rx) = channel();
    let mut app = FilmcraftApp::new(session).with_control(rx);
    app.show_panel(PanelKind::VerticalVideos);
    app.ui.keys.maximized = Some(PanelKind::VerticalVideos);
    app.shorts.duration = 30;
    app.shorts.limit = 3;
    let snapshots = std::env::var_os("FILMCRAFT_UI_SNAPSHOT_DIR").map(std::path::PathBuf::from);
    let mut b = Harness::builder().with_size(egui::vec2(1460., 990.)).with_max_steps(10000);
    if snapshots.is_some() {
        b = b.wgpu();
    }
    let mut h = b.build_eframe(move |_| app);
    let frames = |h: &mut Harness<'_, FilmcraftApp>, n: usize| {
        for _ in 0..n {
            let ctx = h.ctx.clone();
            let mut input = std::mem::take(h.input_mut());
            eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut input);
            *h.input_mut() = input;
            h.step();
        }
    };
    let click = |h: &mut Harness<'_, FilmcraftApp>, name: &str| {
        let (req, reply) = ControlRequest::new("ui.click", json!({"id":name}));
        tx.send(req).unwrap();
        for _ in 0..600 {
            frames(h, 1);
            if let Ok(response) = reply.try_recv() {
                assert_eq!(response["ok"], true, "{name}: {response}");
                frames(h, 5);
                return;
            }
        }
        panic!("no control reply for {name}");
    };
    let shot = |h: &mut Harness<'_, FilmcraftApp>, name: &str| {
        if let Some(dir) = &snapshots {
            std::fs::create_dir_all(dir).unwrap();
            for _ in 0..10 {
                std::thread::sleep(std::time::Duration::from_millis(30));
                frames(h, 1);
            }
            h.render().unwrap().save(dir.join(format!("shorts-{name}.png"))).unwrap();
        }
    };
    frames(&mut h, 6);
    shot(&mut h, "01-search");
    click(&mut h, "shorts.analyze");
    assert_eq!(h.state().shorts.page, "review");
    let end = web_time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let status = h.state_mut().session.execute("shorts.status", json!({})).unwrap();
        if status["finished"] == true {
            assert!(status["error"].is_null(), "{status}");
            assert!(status["proposals"][0]["score"].is_number());
            break;
        }
        assert!(web_time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    frames(&mut h, 5);
    shot(&mut h, "02-review");
    click(&mut h, "shorts.variants.0");
    click(&mut h, "shorts.stream");
    assert_eq!(h.state().shorts.options.layouts, ["cameraTop", "cameraBottom", "pip"]);
    assert!(h.state().shorts.options.auto_camera);
    click(&mut h, "shorts.autoCamera");
    assert!(!h.state().shorts.options.auto_camera);
    click(&mut h, "shorts.autoCamera");
    assert!(h.state().shorts.options.auto_camera);
    click(&mut h, "shorts.frameOverride");
    assert_eq!(h.state_mut().session.execute("shorts.status", json!({})).unwrap()["proposals"][0]["parts"][0]["cameraRect"], json!([0, 0, 28, 28]));
    h.state_mut().shorts.template_name = "Стрим 30".into();
    h.state_mut().shorts.options.caption_offset_y = 33;
    frames(&mut h, 3);
    click(&mut h, "shorts.captionOffsetY.reset");
    assert_eq!(h.state().shorts.options.caption_offset_y, 0);
    h.state_mut().shorts.options.caption_offset_y = -105;
    shot(&mut h, "03-style");
    assert_eq!(h.state().session.project, before);
    click(&mut h, "shorts.create");
    assert_eq!(h.state().shorts.page, "export");
    assert_eq!(h.state().shorts.export_selected.len(), 3);
    for &id in &h.state().shorts.export_selected {
        let seq = h.state().session.project.sequence(id).unwrap();
        assert_eq!(seq.caption_tracks[0].style.offset_y_pixels(seq.settings.height), -105);
    }
    shot(&mut h, "04-export");
    h.state_mut().session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(h.state().session.project, before);
}
