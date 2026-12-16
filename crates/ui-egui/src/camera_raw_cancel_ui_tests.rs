use super::*;
#[cfg(not(target_arch = "wasm32"))]
fn fixture() -> (ImagenorApp, egui::Context) {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
    let ctx = egui::Context::default();
    app.run("file.new", json!({"width":64,"height":48})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color":"#406080"})).unwrap();
    app.run("select.rect", json!({"x":0,"y":0,"width":40,"height":30})).unwrap();
    open(&mut app, &ctx).unwrap();
    (app, ctx)
}
#[cfg(not(target_arch = "wasm32"))]
fn finish(dialog: &mut CameraRawDialog, ctx: &egui::Context) {
    for _ in 0..2000 {
        dialog.poll_render(ctx).unwrap();
        if !dialog.render_pending() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("proxy did not finish");
}
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn camera_raw_cancel_proxy_coalesces_without_publishing_superseded_settings() {
    let (mut app, ctx) = fixture();
    let dialog = app.camera_raw.as_mut().unwrap();
    let revision = dialog.preview_revision;
    let lock = PROXY_WORKER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    dialog.params.exposure = 1.;
    dialog.dirty = true;
    dialog.request_render(&ctx);
    let cancelled = dialog.proxy_cancel.0.clone();
    for exposure in [2., 3.] {
        dialog.params.exposure = exposure;
        dialog.dirty = true;
        dialog.request_render(&ctx);
        assert!(std::sync::Arc::ptr_eq(&cancelled, &dialog.proxy_cancel.0));
    }
    assert!(cancelled.load(std::sync::atomic::Ordering::Relaxed));
    assert!(dialog.render_pending());
    drop(lock);
    finish(dialog, &ctx);
    assert_eq!(dialog.preview_revision, revision);
    assert!(dialog.dirty);
    dialog.request_render(&ctx);
    finish(dialog, &ctx);
    assert_eq!(dialog.preview_revision, revision + 1);
    let latest = dialog.processed.clone();
    dialog.render(&ctx);
    assert_eq!(dialog.processed, latest);
}
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn camera_raw_cancel_drop_signals_queued_proxy_and_never_edits_document() {
    let (mut app, ctx) = fixture();
    let before = app.session.active().unwrap().doc.clone();
    let lock = PROXY_WORKER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let token = {
        let dialog = app.camera_raw.as_mut().unwrap();
        dialog.params.exposure = 1.;
        dialog.dirty = true;
        dialog.request_render(&ctx);
        dialog.proxy_cancel.0.clone()
    };
    drop(app.camera_raw.take());
    assert!(token.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(*app.session.active().unwrap().doc, *before);
    drop(lock);
}
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn camera_raw_cancel_proxy_aborts_before_copying_and_publishing_pixels() {
    let (app, _) = fixture();
    let dialog = app.camera_raw.as_ref().unwrap();
    assert!(dialog.proxy_job().run_until(&|| true).is_none());
}
