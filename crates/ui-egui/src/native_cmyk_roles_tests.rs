//! Native ink picking and preference persistence through Imagenor's existing UI paths.
use crate::{
    ImagenorApp, Services,
    canvas::{ToolEvent, tool_event},
    color_picker_ui, dialogs,
    state::Tool,
    tool_memory,
};
use serde_json::json;

fn chart(depth: u32) -> ImagenorApp {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width":16,"height":8,"mode":"cmyk","depth":depth,"background":"white"})).unwrap();
    app.session
        .edit("CMYK chart", |doc, _| {
            let surface = doc.layers[0].surface_mut().unwrap();
            surface.fill_rect(imagenor_geom::Rect::new(0, 0, 8, 8), &[0.95, 0.1, 0., 0., 1.]);
            surface.fill_rect(imagenor_geom::Rect::new(8, 0, 16, 8), &[0.95, 0.2, 0., 0., 1.]);
            Ok(())
        })
        .unwrap();
    app.ui.tool = Tool::Eyedropper;
    app.sync_views();
    app
}

#[test]
fn native_cmyk_eyedropper_and_picker_preserve_each_role_at_every_depth() {
    for depth in [8, 16, 32] {
        let mut app = chart(depth);
        for (x, target, mods, role) in [(3., "foreground", egui::Modifiers::NONE, 0), (11., "background", egui::Modifiers::ALT, 1)] {
            let surface = app.session.active().unwrap().doc.layers[0].surface().unwrap();
            let expected: [f32; 4] = std::array::from_fn(|i| surface.sample_channel(x as i32, 3, i));
            tool_event(&mut app, ToolEvent::Down { x, y: 3., pressure: 1. }, mods);
            tool_event(&mut app, ToolEvent::Up { x, y: 3. }, mods);
            assert_eq!(app.session.tools.picked_role_cmyk(role), Some(expected));
            let id = color_picker_ui::open(&mut app, target);
            assert_eq!(color_picker_ui::stored_cmyk(&app.ui.dialog_mut(id).unwrap().fields), Some(expected));
            dialogs::cancel(&mut app, id).unwrap();
        }
    }
}

#[test]
fn native_cmyk_same_rgb_roles_survive_json_restart_and_mask_targeting() {
    let mut app = chart(16);
    let rgb = [0.1, 0.2, 0.3, 1.];
    let cyan = [0.9, 0.1, 0., 0.];
    let black = [0., 0., 0., 0.9];
    app.run("tools.setColors", json!({"foreground":rgb,"background":rgb,"foregroundCmyk":cyan,"backgroundCmyk":black})).unwrap();
    app.session.tools.target_mask(true);
    tool_memory::persist(&mut app, &egui::Context::default());
    let saved = app.session.prefs().tool_colors.clone();
    let encoded = serde_json::to_string(&saved).unwrap();
    let mut session = imagenor_engine::Session::new();
    session.prefs.edit(|prefs| prefs.tool_colors = serde_json::from_str(&encoded).unwrap());
    let mut restored = ImagenorApp::new(session, Services::default());
    assert_eq!(restored.session.tools.picked_role_cmyk(0), Some(cyan));
    assert_eq!(restored.session.tools.picked_role_cmyk(1), Some(black));
    assert_eq!(restored.session.tools.matching_cmyk([0.1, 0.2, 0.3]), None);
    restored.session.tools.target_mask(true);
    assert_eq!(restored.session.tools.picked_role_cmyk(0), None);
    restored.session.tools.target_mask(false);
    assert_eq!(restored.session.tools.picked_role_cmyk(1), Some(black));
}

#[test]
fn native_cmyk_picker_sample_cancel_and_fill_child_are_transactional() {
    let mut app = chart(16);
    let before = app.session.tools.foreground;
    let id = color_picker_ui::open(&mut app, "foreground");
    color_picker_ui::sample_at(&mut app, 11., 3.);
    let inks = color_picker_ui::stored_cmyk(&app.ui.dialog_mut(id).unwrap().fields).unwrap();
    dialogs::cancel(&mut app, id).unwrap();
    assert_eq!(app.session.tools.foreground, before);
    let parent = crate::fill_ui::open(&mut app);
    let parent_fields = &mut app.ui.dialog_mut(parent).unwrap().fields;
    parent_fields.insert("contents".into(), json!("color"));
    color_picker_ui::request(parent_fields, "Color Picker");
    color_picker_ui::open_requested(&mut app, parent);
    let child = app.ui.dialogs.last().unwrap().id;
    color_picker_ui::sample_at(&mut app, 11., 3.);
    dialogs::confirm(&mut app, child).unwrap();
    assert_eq!(crate::fill_ui::stored_cmyk(&app.ui.dialog_mut(parent).unwrap().fields), Some(inks));
    dialogs::confirm(&mut app, parent).unwrap();
    let surface = app.session.active().unwrap().doc.layers[0].surface().unwrap();
    for (i, expected) in inks.into_iter().enumerate() {
        assert!((surface.sample_channel(3, 3, i) - expected).abs() < 1e-5);
    }
}

#[test]
fn native_cmyk_stale_fill_color_does_not_reuse_ink_association() {
    let mut app = chart(8);
    app.run("tools.setColors", json!({"foreground":"#112233","foregroundCmyk":[0.8,0.1,0.2,0.3]})).unwrap();
    let mut fields = crate::fill_ui::default_fields(&app);
    assert!(crate::fill_ui::stored_cmyk(&fields).is_some());
    fields.insert("color".into(), json!("#abcdef"));
    assert!(crate::fill_ui::stored_cmyk(&fields).is_none());
}

#[test]
fn native_cmyk_picker_uses_embedded_profile_and_keeps_inks_after_confirmation() {
    use imagenor_cms::{Builtin, Intent, Profile, Transform};
    let mut app = chart(16);
    app.run("edit.assignProfile", json!({"profile":"swop-2013-c3-crpc5"})).unwrap();
    let (rgb, inks) = crate::canvas::native_color(&app, 3., 3., 1, "all").unwrap();
    let bytes = app.session.active().unwrap().doc.icc_profile.as_ref().unwrap();
    let profile = Profile::parse(bytes).unwrap();
    let mut expected = [0.; 3];
    Transform::new(&profile, Builtin::Srgb.profile(), Intent::RelativeColorimetric, true).unwrap().eval_fast(&inks, &mut expected);
    for i in 0..3 {
        assert!((rgb[i] - expected[i].clamp(0., 1.)).abs() < 1e-5, "document ICC: {rgb:?} vs {expected:?}");
    }
    let id = color_picker_ui::open(&mut app, "foreground");
    color_picker_ui::sample_at(&mut app, 3., 3.);
    dialogs::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.tools.picked_role_cmyk(0), Some(inks));
    let reopened = color_picker_ui::open(&mut app, "foreground");
    assert_eq!(color_picker_ui::stored_cmyk(&app.ui.dialog_mut(reopened).unwrap().fields), Some(inks));
    dialogs::cancel(&mut app, reopened).unwrap();
}
