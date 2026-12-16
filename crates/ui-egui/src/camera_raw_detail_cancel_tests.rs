use super::*;
#[cfg(not(target_arch = "wasm32"))]
fn finish(preview: &mut DetailPreview, revision: u64) {
    for _ in 0..2000 {
        preview.poll(revision);
        if !preview.pending() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("detail did not finish");
}
#[test]
fn camera_raw_cancel_detail_returns_no_partial_surface() {
    let source = Surface::with_default(imagenor_color::PixelFormat::RGBA16, &[0.2, 0.4, 0.6, 0.5]);
    let before = source.clone();
    let params = CameraRaw { exposure: 1., ..Default::default() };
    assert!(develop_until(&source, None, PixelRect::new(0, 0, 16, 12), &params, &Coverage::None, &|| true).is_none());
    assert_eq!(source, before);
}
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn camera_raw_cancel_detail_coalesces_parameters_even_before_proxy_revision_changes() {
    let source = Surface::with_default(imagenor_color::PixelFormat::RGBA16, &[0.2, 0.4, 0.6, 0.5]);
    let area = PixelRect::new(0, 0, 16, 12);
    let mut preview = DetailPreview::new(source.clone(), area, Coverage::None);
    let ctx = Context::default();
    let old = CameraRaw { exposure: 1., ..Default::default() };
    let latest = CameraRaw { exposure: 2., ..Default::default() };
    let lock = DETAIL_WORKER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    preview.request(&ctx, 1, &old);
    let cancelled = preview.cancel.clone();
    preview.sync_settings(&latest);
    preview.request(&ctx, 1, &latest);
    assert!(Arc::ptr_eq(&cancelled, &preview.cancel));
    assert!(cancelled.load(Ordering::Relaxed));
    drop(lock);
    finish(&mut preview, 1);
    assert!(preview.result.is_none());
    assert!(preview.error.is_none());
    assert_eq!(preview.failed_revision, None);
    preview.request(&ctx, 1, &latest);
    finish(&mut preview, 1);
    assert_eq!(preview.result.as_ref().unwrap().1, imagenor_engine::lens_cmds::camera_raw_surface(&source, area, &latest));
    assert!(preview.sample([0.5, 0.5], 1, false, &old).is_none());
}
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn camera_raw_cancel_detail_drop_signals_queued_work() {
    let source = Surface::with_default(imagenor_color::PixelFormat::RGBA8, &[0.2, 0.4, 0.6, 1.]);
    let mut preview = DetailPreview::new(source, PixelRect::new(0, 0, 16, 12), Coverage::None);
    let lock = DETAIL_WORKER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    preview.request(&Context::default(), 1, &CameraRaw { exposure: 1., ..Default::default() });
    let cancelled = preview.cancel.clone();
    drop(preview);
    assert!(cancelled.load(Ordering::Relaxed));
    drop(lock);
}
