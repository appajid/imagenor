//! The production first launch keeps Imagenor's English UI independently of document text languages.
#![cfg(not(target_arch = "wasm32"))]

use egui_kittest::{Harness, kittest::Queryable};
use imagenor_ui_egui::{ImagenorApp, i18n};

#[test]
fn native_first_launch_keeps_the_english_ui() {
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 800.0)).with_max_steps(64).build_eframe(|cc| {
        ImagenorApp::setup_context(&cc.egui_ctx, Default::default());
        ImagenorApp::new(imagenor_engine::Session::new(), Default::default())
    });
    h.run_steps(4);
    assert_eq!(h.state().session.prefs().interface.language, "en");
    assert_eq!(i18n::current(), i18n::Lang::EN);
    assert!(h.query_by_label("File").is_some(), "the first-launch menu uses English");
}
