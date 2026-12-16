//! Original UI interaction regressions for the adapted priority batch.
use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

type H = Harness<'static, ImagenorApp>;

fn harness(channels: bool) -> H {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    for name in ["Bottom", "Top"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
    }
    app.ui.theme = crate::theme::ThemeKind::ProMedium;
    app.ui.dock_tabs.layers = usize::from(channels);
    app.ui.dock.collapsed = vec![crate::dock::Group::Color, crate::dock::Group::Properties, crate::dock::Group::History, crate::dock::Group::Navigator];
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_max_steps(64).build_eframe(move |cc| {
        ImagenorApp::setup_context(&cc.egui_ctx, crate::theme::ThemeKind::ProMedium);
        app
    });
    h.run_steps(4);
    h
}

fn drop_on_new(h: &mut H, name: &str, alt: bool) {
    let id = h.state().session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2.id.0;
    let from = crate::layer_row_ui::recorded(&h.ctx).into_iter().find(|r| r.layer == id).unwrap().name.unwrap().center();
    let to = h.get_by_label("Create a new layer").rect().center();
    let modifiers = if alt { egui::Modifiers::ALT } else { egui::Modifiers::NONE };
    h.event(egui::Event::ModifiersChanged(modifiers));
    h.event(egui::Event::PointerMoved(from));
    h.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers });
    h.step();
    for k in 1..=12 {
        h.event(egui::Event::PointerMoved(from.lerp(to, k as f32 / 12.0)));
        h.step();
    }
    h.event(egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers });
    h.run_steps(3);
}

#[test]
fn alt_footer_drop_opens_duplicate_for_the_dropped_row_without_editing() {
    for name in ["Top", "Bottom"] {
        let mut h = harness(false);
        let before = h.state().session.active().unwrap().history.past_len();
        drop_on_new(&mut h, name, true);
        let d = h.state().ui.dialogs.last().expect("Duplicate dialog");
        assert!(crate::duplicate_layer_ui::owns(&d.fields));
        assert_eq!(d.fields["name"], json!(format!("{name} copy")));
        assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 3);
        assert_eq!(h.state().session.active().unwrap().history.past_len(), before);
    }
}

#[test]
fn ordinary_footer_drop_still_duplicates_immediately() {
    let mut h = harness(false);
    let before = h.state().session.active().unwrap().history.past_len();
    drop_on_new(&mut h, "Top", false);
    assert!(h.state().ui.dialogs.is_empty());
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.layers.len(), 4);
    assert_eq!(st.doc.layers.last().unwrap().name, "Top copy");
    assert_eq!(st.history.past_len(), before + 1);
}

fn enabled(h: &H, label: &str) -> bool {
    !h.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn quick_mask_footer_exits_and_restores_the_selection() {
    let mut h = harness(true);
    h.state_mut().run("select.rect", json!({"x": 8, "y": 6, "width": 32, "height": 24})).unwrap();
    let before = h.state_mut().run("document.inspect", json!({})).unwrap()["selectionBounds"].clone();
    assert!(enabled(&h, "Save selection as channel"));
    assert!(!enabled(&h, "Delete current channel"));
    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    h.run_steps(3);
    assert!(!enabled(&h, "Save selection as channel"));
    assert!(enabled(&h, "Delete current channel"));
    h.get_by_label("Delete current channel").click();
    h.run_steps(3);
    assert!(h.state().session.active().unwrap().doc.quick_mask.is_none());
    assert_eq!(h.state_mut().run("document.inspect", json!({})).unwrap()["selectionBounds"], before);
    assert!(enabled(&h, "Save selection as channel"));
}

#[test]
fn empty_quick_mask_footer_exit_shows_the_common_notice() {
    let mut h = harness(true);
    h.state_mut().run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#000000"})).unwrap();
    h.run_steps(3);
    h.get_by_label("Delete current channel").click();
    h.run_steps(3);
    assert!(h.state().session.active().unwrap().doc.quick_mask.is_none());
    assert_eq!(h.state().ui.dialogs.last().unwrap().fields["message"], "No pixels are selected.");
}
