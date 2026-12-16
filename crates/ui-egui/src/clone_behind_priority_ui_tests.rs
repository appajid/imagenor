use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
fn fixture() -> ImagenorApp {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":64,"height":48,"background":"transparent"})).unwrap();
    app.ui.tool = Tool::CloneStamp;
    app.ui.clone_source = Some([16., 24.]);
    app
}
#[test]
fn clone_behind_real_mode_dropdown_carries_choice_to_stroke_parameters() {
    let app = fixture();
    let mut h = Harness::builder().with_size(egui::vec2(1200., 700.)).build_ui_state(
        |ui, app: &mut ImagenorApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                ui.horizontal(|ui| {
                    options_bar(app, ui, Tool::CloneStamp);
                });
            }
        },
        app,
    );
    ImagenorApp::setup_context(&h.ctx, crate::theme::ThemeKind::Studio);
    h.run_steps(4);
    h.get_all_by_role(egui::accesskit::Role::ComboBox).find(|c| c.accesskit_node().value().as_deref() == Some("Normal")).unwrap().click();
    h.run();
    h.get_by_label("Behind").click();
    h.run();
    assert_eq!(h.state().ui.tool_options.clone_mode, "Behind");
    assert_eq!(clone_params(h.state()).unwrap()["mode"], "Behind");
    assert!(finish_stroke(h.state_mut(), Tool::CloneStamp, &[[48., 24., 1.]], egui::Modifiers::NONE));
    assert_eq!(h.state().session.journal.last().unwrap().1["mode"], "Behind");
}
#[test]
fn clone_behind_cycle_changes_stamp_mode_and_preserves_layer_blend() {
    let mut app = fixture();
    let before = app.session.active().unwrap().doc.layer(app.session.active().unwrap().active_layer.unwrap()).unwrap().blend;
    crate::blend_keys::press(&mut app, 1);
    assert_eq!(app.ui.tool_options.clone_mode, "Dissolve");
    crate::blend_keys::press(&mut app, 1);
    assert_eq!(app.ui.tool_options.clone_mode, "Behind");
    crate::blend_keys::press(&mut app, 1);
    assert_eq!(app.ui.tool_options.clone_mode, "Darken");
    crate::blend_keys::press(&mut app, -1);
    assert_eq!(app.ui.tool_options.clone_mode, "Behind");
    assert_eq!(app.session.active().unwrap().doc.layer(app.session.active().unwrap().active_layer.unwrap()).unwrap().blend, before);
    app.ui.tool = Tool::Healing;
    assert!(clone_params(&app).unwrap().get("mode").is_none());
}
#[test]
fn clone_behind_persists_and_reset_tool_restores_normal_without_touching_other_tools() {
    let mut app = fixture();
    app.ui.tool_options.clone_mode = "Behind".into();
    app.ui.tool_options.gradient_reverse = true;
    let bytes = serde_json::to_vec(&app.ui.tool_options).unwrap();
    let restored: crate::state::ToolOptions = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.clone_mode, "Behind");
    crate::tool_reset::reset_options(&mut app.ui.tool_options, Tool::CloneStamp);
    assert_eq!(app.ui.tool_options.clone_mode, "Normal");
    assert!(app.ui.tool_options.gradient_reverse);
    let mut old = serde_json::to_value(restored).unwrap();
    old.as_object_mut().unwrap().remove("clone_mode");
    let restored: crate::state::ToolOptions = serde_json::from_value(old).unwrap();
    assert_eq!(restored.clone_mode, "Normal");
}
