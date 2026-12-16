//! Synthetic RAW integration coverage for #22207, #22238 and #22287.
use super::*;
use egui_kittest::kittest::Queryable;
use imagenor_engine::file_cmds::{RawSaveInput, save_raw_images};
use imagenor_engine::jobs::JobCtx;
use imagenor_engine::raw_save_options::*;
use std::sync::Arc;

fn queued(n: usize) -> (ImagenorApp, Vec<u8>) {
    let (mut app, dng) = raw_app();
    for i in 0..n {
        app.open_bytes(&format!("image-{i}.dng"), &dng).unwrap();
    }
    (app, dng)
}
fn opened(n: usize) -> (ImagenorApp, egui::Context, Vec<u8>) {
    let (mut app, dng) = queued(n);
    let ctx = egui::Context::default();
    batch::open_pending(&mut app, &ctx).unwrap();
    (app, ctx, dng)
}
fn control(app: &mut ImagenorApp, ctx: &egui::Context, ui: Value) -> Result<Value, String> {
    menu(app, ctx, "filter.cameraRaw", &json!({"ui":ui})).unwrap()
}
fn strip(app: &ImagenorApp) -> Value {
    app.camera_raw.as_ref().unwrap().filmstrip.as_ref().unwrap().describe()
}
fn pump(app: &mut ImagenorApp) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !app.session.jobs().is_empty() || app.raw_open_batch.is_some() {
        assert!(std::time::Instant::now() < end, "RAW job stalled");
        assert!(app.session.jobs().len() <= 1, "redevelops must be serial");
        for event in app.session.poll_jobs() {
            on_job_event(app, &event);
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}
#[test]
fn priority_raw_queue_keeps_order_and_appends_without_losing_history() {
    let (mut app, ctx, dng) = opened(3);
    assert_eq!(strip(&app)["items"].as_array().unwrap().len(), 3);
    assert_eq!(strip(&app)["items"][0]["name"], "image-0.dng");
    control(&mut app, &ctx, json!({"set":{"exposure":1.5}})).unwrap();
    app.open_bytes("later.dng", &dng).unwrap();
    batch::open_pending(&mut app, &ctx).unwrap();
    assert_eq!(strip(&app)["items"].as_array().unwrap().len(), 4);
    control(&mut app, &ctx, json!({"undo":true})).unwrap();
    assert_eq!(strip(&app)["items"][0]["params"]["exposure"], 0.0);
    assert_eq!(strip(&app)["items"][3]["name"], "later.dng");
}
#[test]
fn priority_raw_selective_edits_copy_reset_and_global_history() {
    let (mut app, ctx, _) = opened(3);
    control(&mut app, &ctx, json!({"set":{"show":1,"tint":17}})).unwrap();
    control(&mut app, &ctx, json!({"set":{"show":0,"select":[1],"exposure":1.25}})).unwrap();
    let s = strip(&app);
    assert_eq!(s["selected"], json!([0, 1]));
    assert_eq!(s["items"][1]["params"]["tint"], 17.0);
    assert_eq!(s["items"][1]["params"]["exposure"], 1.25);
    assert_eq!(s["items"][2]["params"]["exposure"], 0.0);
    control(&mut app, &ctx, json!({"copy":["light"]})).unwrap();
    control(&mut app, &ctx, json!({"set":{"show":2},"paste":true})).unwrap();
    assert_eq!(strip(&app)["items"][2]["params"]["exposure"], 1.25);
    control(&mut app, &ctx, json!({"undo":true})).unwrap();
    assert_eq!(strip(&app)["items"][2]["params"]["exposure"], 0.0);
    control(&mut app, &ctx, json!({"redo":true})).unwrap();
    control(&mut app, &ctx, json!({"resetToOpen":true})).unwrap();
    assert_eq!(strip(&app)["items"][2]["params"]["exposure"], 0.0);
}
#[test]
fn priority_raw_invalid_mixed_requests_are_atomic() {
    let (mut app, ctx, _) = opened(3);
    let original = strip(&app);
    for ui in [
        json!({"set":{"show":2,"select":[999],"exposure":1}}),
        json!({"set":{"show":2},"copy":["crop"]}),
        json!({"set":{"show":2},"saveImages":{"format":"dng"}}),
    ] {
        assert!(control(&mut app, &ctx, ui).is_err());
        assert_eq!(strip(&app), original);
        assert!(app.ui.camera_raw_copied.is_none());
    }
}
#[test]
fn priority_raw_open_selected_and_remember_shown_success_only() {
    let (mut app, ctx, _) = opened(3);
    control(&mut app, &ctx, json!({"set":{"select":[2],"exposure":0.5,"contrast":8}})).unwrap();
    let r = control(&mut app, &ctx, json!({"commit":true})).unwrap();
    assert_eq!(r["files"].as_array().unwrap().len(), 2, "{r}");
    assert!(app.camera_raw.is_none());
    assert_eq!(app.session.documents().len(), 2);
    for st in app.session.documents() {
        assert_eq!(st.revision, st.saved_revision);
    }
    assert_eq!(app.ui.camera_raw_previous.as_ref().unwrap().exposure, 0.5);
}
#[test]
fn priority_raw_failed_shown_does_not_replace_previous_or_other_source() {
    let (mut app, _) = queued(2);
    app.pending_raw_open.as_mut().unwrap().bytes = Some(Arc::new(vec![0; 8]));
    app.ui.camera_raw_previous = Some(CameraRaw { exposure: 2.0, ..Default::default() });
    let ctx = egui::Context::default();
    batch::open_pending(&mut app, &ctx).unwrap();
    control(&mut app, &ctx, json!({"set":{"select":[1],"exposure":1}})).unwrap();
    let r = control(&mut app, &ctx, json!({"commit":true})).unwrap();
    assert_eq!(r["errors"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["files"].as_array().unwrap().len(), 1);
    assert_eq!(app.ui.camera_raw_previous.as_ref().unwrap().exposure, 2.0);
    assert_eq!(app.session.documents().len(), 2, "failed import remains available");
}
#[test]
fn priority_raw_cancel_preserves_changed_and_unrelated_documents() {
    let (mut app, ctx, _) = opened(2);
    let changed = app.session.active().unwrap().doc.id;
    app.session.execute("image.imageSize", json!({"width":24,"height":16})).unwrap();
    app.session.execute("file.new", json!({"width":8,"height":8})).unwrap();
    let other = app.session.active().unwrap().doc.id;
    control(&mut app, &ctx, json!({"cancel":true})).unwrap();
    let ids: Vec<_> = app.session.documents().iter().map(|s| s.doc.id).collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&changed) && ids.contains(&other));
}
#[test]
fn priority_raw_async_open_runs_serially_through_final_filter() {
    let (mut app, ctx, _) = opened(3);
    control(&mut app, &ctx, json!({"set":{"select":[1,2],"exposure":0.75,"contrast":12}})).unwrap();
    app.background_jobs = true;
    control(&mut app, &ctx, json!({"commit":true})).unwrap();
    pump(&mut app);
    let r = app.ui.camera_raw_last_open.as_ref().unwrap();
    assert_eq!(r["files"].as_array().unwrap().len(), 3, "{r}");
    assert!(r["errors"].as_array().unwrap().is_empty(), "{r}");
    assert_eq!(app.ui.camera_raw_previous.as_ref().unwrap().exposure, 0.75);
}
#[test]
fn priority_raw_async_open_cancel_stops_remaining_queue() {
    let (mut app, ctx, _) = opened(3);
    control(&mut app, &ctx, json!({"set":{"select":[1,2],"exposure":1}})).unwrap();
    app.background_jobs = true;
    control(&mut app, &ctx, json!({"commit":true})).unwrap();
    let id = app.session.jobs()[0].id;
    assert!(app.session.cancel_job(id));
    pump(&mut app);
    let r = app.ui.camera_raw_last_open.as_ref().unwrap();
    assert_eq!(r["stopped"], true, "{r}");
    assert!(r["files"].as_array().unwrap().is_empty());
    assert_eq!(app.session.documents().len(), 3);
    assert!(app.ui.camera_raw_previous.is_none());
}
fn disk_app() -> (ImagenorApp, egui::Context, tempfile::TempDir, Vec<u8>) {
    let dir = tempfile::tempdir().unwrap();
    let (mut app, dng) = queued(2);
    app.services.write = Some(Box::new(|p, b| std::fs::write(p, b).map_err(|e| e.to_string())));
    let p0 = dir.path().join("image-0.dng");
    let p1 = dir.path().join("image-1.dng");
    std::fs::write(&p0, &dng).unwrap();
    std::fs::write(&p1, &dng).unwrap();
    app.pending_raw_open.as_mut().unwrap().path = Some(p0.to_string_lossy().into_owned());
    app.pending_raw_opens[0].path = Some(p1.to_string_lossy().into_owned());
    let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" crs:HasCrop="True" crs:CropTop="0.2" dc:title="తెలుగు हिन्दी"><crs:MaskGroupBasedCorrections>keep-mask</crs:MaskGroupBasedCorrections></rdf:Description></rdf:RDF></x:xmpmeta>"#;
    std::fs::write(p0.with_extension("xmp"), xmp).unwrap();
    let ctx = egui::Context::default();
    batch::open_pending(&mut app, &ctx).unwrap();
    (app, ctx, dir, dng)
}
#[test]
fn priority_raw_done_saves_all_sidecars_preserving_unknown_metadata_and_originals() {
    let (mut app, ctx, dir, dng) = disk_app();
    control(&mut app, &ctx, json!({"set":{"exposure":1.5}})).unwrap();
    let r = control(&mut app, &ctx, json!({"done":true})).unwrap();
    assert_eq!(r["files"].as_array().unwrap().len(), 2, "{r}");
    assert!(r["errors"].as_array().unwrap().is_empty());
    let text = std::fs::read_to_string(dir.path().join("image-0.xmp")).unwrap();
    for s in ["CropTop", "keep-mask", "తెలుగు हिन्दी"] {
        assert!(text.contains(s), "{text}");
    }
    let mut params = CameraRaw::default();
    imagenor_io::camera_raw_xmp::load(&mut params, text.as_bytes()).unwrap();
    assert_eq!(params.exposure, 1.5);
    assert_eq!(std::fs::read(dir.path().join("image-0.dng")).unwrap(), dng);
    assert!(app.session.documents().is_empty());
    assert_eq!(app.ui.camera_raw_previous.as_ref().unwrap().exposure, 1.5);
}
#[test]
fn priority_raw_done_partial_failure_keeps_editor_and_can_retry() {
    let (mut app, ctx, dir, _) = disk_app();
    let path = dir.path().join("image-1.xmp");
    std::fs::write(&path, b"broken XML").unwrap();
    let r = control(&mut app, &ctx, json!({"done":true})).unwrap();
    assert_eq!(r["errors"].as_array().unwrap().len(), 1);
    assert!(app.camera_raw.is_some());
    assert_eq!(app.session.documents().len(), 2);
    assert!(app.ui.camera_raw_previous.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), b"broken XML");
    assert!(save_images::summary(&app).unwrap().2);
    std::fs::remove_file(path).unwrap();
    let r = control(&mut app, &ctx, json!({"done":true})).unwrap();
    assert!(r["errors"].as_array().unwrap().is_empty());
    assert!(app.camera_raw.is_none());
}
fn opts(dir: &std::path::Path) -> SaveImagesOptions {
    let mut o = SaveImagesOptions::default();
    o.parts = vec![Some(NamePart::Name(NameCase::AsIs)), Some(NamePart::Text("-".into())), Some(NamePart::Serial { digits: 3 }), None];
    o.destination = SaveDestination::NewLocation;
    o.folder = dir.to_string_lossy().into_owned();
    o.format = SaveFormat::Png;
    o.depth = SaveDepth::Bits16;
    o.space = SaveSpace::DisplayP3;
    o.resolution = 300;
    o
}
#[test]
fn priority_raw_save_images_preserves_depth_profile_resolution_and_source() {
    let (app, dng) = raw_app();
    let dir = tempfile::tempdir().unwrap();
    let mut options = opts(dir.path());
    options.resize = true;
    options.fit = SaveFit::WidthHeight;
    options.width = 24;
    options.height = 16;
    let input = RawSaveInput::new("original.dng", None, CameraRaw::default(), imagenor_io::raw::Demosaic::Ahd).bytes(Arc::new(dng));
    let report = save_raw_images(app.session.prefs(), &[input], &options, &JobCtx::new());
    assert!(report["errors"].as_array().unwrap().is_empty(), "{report}");
    let path = report["files"][0].as_str().unwrap();
    let bytes = std::fs::read(path).unwrap();
    let imported = imagenor_io::import(path, &bytes).unwrap().document;
    assert_eq!(imported.depth, imagenor_doc::SampleType::U16);
    assert_eq!((imported.size.width, imported.size.height), (24, 16));
    assert!((imported.resolution_dpi - 300.0).abs() < 0.1);
    assert_eq!(imported.icc_profile.as_deref(), Some(&imagenor_cms::Builtin::DisplayP3.profile().to_bytes().to_vec()));
    assert!(app.session.documents().is_empty());
}
#[test]
fn priority_raw_save_images_reports_partial_errors_and_never_overwrites() {
    let (app, dng) = raw_app();
    let dir = tempfile::tempdir().unwrap();
    let options = opts(dir.path());
    let inputs: Vec<_> = [("good.dng", dng.clone()), ("bad.dng", vec![0; 8]), ("last.dng", dng)]
        .into_iter()
        .map(|(name, b)| RawSaveInput::new(name, None, CameraRaw::default(), imagenor_io::raw::Demosaic::Ahd).bytes(Arc::new(b)))
        .collect();
    let r = save_raw_images(app.session.prefs(), &inputs, &options, &JobCtx::new());
    assert_eq!(r["files"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(r["errors"].as_array().unwrap().len(), 1);
    assert_eq!(r["nextBegin"], options.begin + 3);
    let originals: Vec<_> =
        r["files"].as_array().unwrap().iter().map(|p| (p.as_str().unwrap().to_owned(), std::fs::read(p.as_str().unwrap()).unwrap())).collect();
    let again = save_raw_images(app.session.prefs(), &inputs, &options, &JobCtx::new());
    assert!(again["files"].as_array().unwrap().is_empty());
    assert_eq!(again["errors"].as_array().unwrap().len(), 3);
    for (p, b) in originals {
        assert_eq!(std::fs::read(p).unwrap(), b);
    }
}
#[test]
fn priority_raw_save_images_cancel_before_start_writes_nothing() {
    let (app, dng) = raw_app();
    let dir = tempfile::tempdir().unwrap();
    let options = opts(dir.path());
    let ctx = JobCtx::new();
    ctx.cancel();
    let input = RawSaveInput::new("a.dng", None, CameraRaw::default(), imagenor_io::raw::Demosaic::Ahd).bytes(Arc::new(dng));
    let r = save_raw_images(app.session.prefs(), &[input], &options, &ctx);
    assert_eq!(r["stopped"], true);
    assert!(r["files"].as_array().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn priority_raw_save_command_rejects_unsupported_options_before_writing() {
    let (mut app, _) = raw_app();
    let dir = tempfile::tempdir().unwrap();
    let base = serde_json::to_value(opts(dir.path())).unwrap();
    for (key, value) in [("format", json!("dng")), ("removeLocation", json!(true)), ("metadata", json!("copyrightOnly")), ("bogus", json!(1))] {
        let mut o = base.clone();
        o[key] = value;
        assert!(app.session.execute("file.rawSaveImages", json!({"files":[{"path":"missing.dng"}],"options":o})).is_err());
    }
    assert!(app.session.execute("file.rawSaveImages", json!({"files":[{"path":"missing.dng","settings":{"crop":true}}],"options":base})).is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
#[test]
fn priority_raw_save_ui_uses_selected_images_and_retains_editor() {
    let (mut app, ctx, _) = opened(3);
    let dir = tempfile::tempdir().unwrap();
    control(&mut app, &ctx, json!({"set":{"select":[2],"exposure":0.5}})).unwrap();
    let before: Vec<_> = app.session.documents().iter().map(|s| (s.doc.id, s.revision)).collect();
    let r = control(&mut app, &ctx, json!({"saveImages":opts(dir.path())})).unwrap();
    assert_eq!(r["files"].as_array().unwrap().len(), 2, "{r}");
    assert!(r["errors"].as_array().unwrap().is_empty());
    assert!(app.camera_raw.is_some());
    assert!(app.ui.camera_raw_previous.is_none());
    assert_eq!(app.session.documents().iter().map(|s| (s.doc.id, s.revision)).collect::<Vec<_>>(), before);
    assert_eq!(control(&mut app, &ctx, json!({"saveStatus":true})).unwrap()["pending"], false);
}
#[test]
fn priority_raw_native_filmstrip_picker_and_save_dialog_render() {
    let (app, _) = queued(3);
    let builder = egui_kittest::Harness::builder().with_size(egui::vec2(1360.0, 900.0)).with_max_steps(1000);
    let builder = if std::env::var_os("IMAGENOR_RAW_SNAPSHOTS").is_some() { builder.wgpu() } else { builder };
    let mut initialized = false;
    let mut h = builder.build_ui_state(
        move |ui, app| {
            if !initialized {
                ImagenorApp::setup_context(ui.ctx(), crate::theme::ThemeKind::ALL[0]);
                initialized = true;
                return;
            }
            ui.ctx().set_embed_viewports(true);
            show(app, ui.ctx());
        },
        app,
    );
    h.run();
    if let Some(dir) = std::env::var_os("IMAGENOR_RAW_SNAPSHOTS") {
        std::fs::create_dir_all(&dir).unwrap();
        h.render().unwrap().save(std::path::Path::new(&dir).join("01-raw-filmstrip.png")).unwrap();
    }
    assert_eq!(strip(h.state())["items"].as_array().unwrap().len(), 3);
    let at = h.get_by_label("image-1.dng").rect().center();
    h.hover_at(at);
    h.run_steps(1);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::COMMAND });
    h.run_steps(1);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(1);
    h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.run();
    assert_eq!(strip(h.state())["selected"], json!([0, 1]), "at={at:?} strip={} status={}", strip(h.state()), h.state().ui.status);
    assert_eq!(strip(h.state())["shown"], 0);
    let ctx = h.ctx.clone();
    control(h.state_mut(), &ctx, json!({"set":{"select":[1,2]}})).unwrap();
    batch::action(h.state_mut(), &ctx, "sync").unwrap();
    h.run();
    if let Some(dir) = std::env::var_os("IMAGENOR_RAW_SNAPSHOTS") {
        h.render().unwrap().save(std::path::Path::new(&dir).join("02-raw-synchronize.png")).unwrap();
    }
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().camera_raw.as_ref().unwrap().settings_picker.is_none());
    save_images::park(h.state_mut()).unwrap();
    h.run();
    if let Some(dir) = std::env::var_os("IMAGENOR_RAW_SNAPSHOTS") {
        h.render().unwrap().save(std::path::Path::new(&dir).join("03-raw-save-options.png")).unwrap();
    }
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().camera_raw.is_some());
}

#[test]
fn priority_raw_auto_defaults_are_per_image_and_resettable() {
    let (mut app, dng) = raw_app();
    app.session.edit_prefs(|p| p.raw_defaults.apply_auto_tone = true);
    app.open_bytes("auto.dng", &dng).unwrap();
    let ctx = egui::Context::default();
    batch::open_pending(&mut app, &ctx).unwrap();
    let original = strip(&app)["items"][0]["params"]["exposure"].as_f64().unwrap();
    assert!(original.is_finite() && original.abs() <= 5.0 && original.abs() > 0.01);
    control(&mut app, &ctx, json!({"set":{"exposure":4.5}})).unwrap();
    control(&mut app, &ctx, json!({"resetToDefault":true})).unwrap();
    assert_eq!(strip(&app)["items"][0]["params"]["exposure"].as_f64().unwrap(), original);
}
#[test]
fn priority_raw_previous_settings_apply_only_to_selected_supported_fields() {
    let (mut app, ctx, _) = opened(3);
    app.ui.camera_raw_previous = Some(CameraRaw { exposure: 1.75, tint: 12.0, ..Default::default() });
    control(&mut app, &ctx, json!({"set":{"select":[2]},"applyPrevious":true})).unwrap();
    let s = strip(&app);
    assert_eq!(s["items"][0]["params"]["exposure"], 1.75);
    assert_eq!(s["items"][2]["params"]["tint"], 12.0);
    assert_eq!(s["items"][1]["params"]["exposure"], 0.0);
}
#[test]
fn priority_raw_save_background_reports_and_remembers_counter() {
    let (mut app, ctx, _) = opened(2);
    let dir = tempfile::tempdir().unwrap();
    app.background_jobs = true;
    control(&mut app, &ctx, json!({"set":{"select":[1]}})).unwrap();
    let r = control(&mut app, &ctx, json!({"saveImages":opts(dir.path())})).unwrap();
    assert_eq!(r["pending"], true);
    pump(&mut app);
    assert!(app.raw_save_images.is_none());
    assert!(app.camera_raw.is_some());
    let report = app.ui.camera_raw_save_result.as_ref().unwrap();
    assert_eq!(report["files"].as_array().unwrap().len(), 2, "{report}");
    assert_eq!(app.ui.camera_raw_save_options.begin, 3);
}
#[test]
fn priority_raw_supported_writers_reopen_with_icc_and_expected_depth() {
    let (app, dng) = raw_app();
    let dir = tempfile::tempdir().unwrap();
    for format in [SaveFormat::Jpeg, SaveFormat::Tiff, SaveFormat::Psd] {
        let mut options = opts(dir.path());
        options.format = format;
        let input = RawSaveInput::new("format.dng", None, CameraRaw::default(), imagenor_io::raw::Demosaic::Ahd).bytes(Arc::new(dng.clone()));
        let r = save_raw_images(app.session.prefs(), &[input], &options, &JobCtx::new());
        assert!(r["errors"].as_array().unwrap().is_empty(), "{r}");
        let path = r["files"][0].as_str().unwrap();
        let doc = imagenor_io::import(path, &std::fs::read(path).unwrap()).unwrap().document;
        assert_eq!(doc.depth, if format == SaveFormat::Jpeg { imagenor_doc::SampleType::U8 } else { imagenor_doc::SampleType::U16 });
        assert_eq!(doc.icc_profile.as_deref(), Some(&imagenor_cms::Builtin::DisplayP3.profile().to_bytes().to_vec()));
    }
}

#[test]
fn priority_raw_naming_is_bounded_unicode_safe_and_serials_saturate() {
    let dir = tempfile::tempdir().unwrap();
    let mut o = opts(dir.path());
    o.begin = 7;
    o.extension = ExtensionCase::Upper;
    assert_eq!(o.name_at(&NameInput::new("తెలుగు.dng"), 1), "తెలుగు-008.PNG");
    assert_eq!(o.after_save(3).begin, 10);
    o.begin = u32::MAX;
    assert_eq!(o.after_save(99).begin, u32::MAX);
    for name in ["../../escape.dng", "CON.dng", "\0bad.dng", "a/b\\c.dng"] {
        let result = o.name_at(&NameInput::new(name), 0);
        assert!(!result.contains('/') && !result.contains('\\') && !result.contains('\0'), "{result}");
    }
    o.parts = vec![Some(NamePart::Text("अ".repeat(400_000)))];
    let name = o.name_at(&NameInput::new("input.dng"), 0);
    assert!(name.len() <= imagenor_engine::raw_save_options::naming::MAX_EXPANDED_BYTES + 4, "{}", name.len());
}
#[test]
fn priority_raw_resize_modes_preserve_proportions_and_do_not_enlarge() {
    let dir = tempfile::tempdir().unwrap();
    let mut o = opts(dir.path());
    o.resize = true;
    o.width = 3000;
    o.height = 2000;
    o.side = 2000;
    o.megapixels = 6.0;
    o.percent = 50.0;
    for (fit, expected) in [
        (SaveFit::WidthHeight, (3000, 2000)),
        (SaveFit::Dimensions, (3000, 2000)),
        (SaveFit::LongSide, (2000, 1333)),
        (SaveFit::ShortSide, (3000, 2000)),
        (SaveFit::Megapixels, (3000, 2000)),
        (SaveFit::Percentage, (3000, 2000)),
    ] {
        o.fit = fit;
        assert_eq!(o.fitted(6000, 4000), expected);
        assert!(o.problem().is_none());
    }
    o.fit = SaveFit::Percentage;
    o.percent = 200.0;
    assert_eq!(o.fitted(48, 32), (48, 32));
    o.dont_enlarge = false;
    assert_eq!(o.fitted(48, 32), (96, 64));
    o.percent = f64::NAN;
    assert!(o.problem().is_some());
    o.percent = 0.0;
    assert!(o.problem().is_some());
}
