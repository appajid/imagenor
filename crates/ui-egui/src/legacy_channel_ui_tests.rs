use crate::ImagenorApp;
use crate::shortcut_dispatch::{Focus, bindings, dispatch_pressed};
use egui::{Key, Modifiers};
use imagenor_engine::channel_cmds::ChannelTarget;
use serde_json::json;
fn new_app(mode: &str, depth: u32) -> ImagenorApp {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width":16,"height":16,"mode":mode,"depth":depth})).unwrap();
    app.run("prefs.set", json!({"path":"useLegacyChannelShortcuts","value":true})).unwrap();
    app
}
fn owner(app: &ImagenorApp, key: &str) -> Option<String> {
    let key = crate::shortcuts::parse(key).unwrap();
    bindings(app).into_iter().find(|(_, binding)| *binding == key).map(|(id, _)| id)
}
fn modifiers(mut m: Modifiers) -> Modifiers {
    if !cfg!(target_os = "macos") && m.command {
        m.ctrl = true;
    }
    m
}
fn event(key: Key, mods: Modifiers) -> egui::Event {
    egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers: modifiers(mods) }
}
fn dispatch(app: &mut ImagenorApp, events: Vec<egui::Event>) {
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput { events, ..Default::default() });
    dispatch_pressed(app, &ctx, Focus::None, false);
    ctx.end_pass().textures_delta.clear();
}
#[test]
fn measured_layouts_and_unmeasured_depths_keep_their_keys() {
    for mode in ["rgb", "cmyk", "lab", "gray"] {
        for depth in [8, 16, 32] {
            let app = new_app(mode, depth);
            let expected = if mode == "rgb" || (depth == 8 && mode != "gray") {
                "channel.target.slot3"
            } else if depth == 8 {
                "channel.target.composite"
            } else {
                "view.actualPixels"
            };
            assert_eq!(owner(&app, "Cmd+1").as_deref(), Some(expected), "{mode}/{depth}");
            if mode == "rgb" || depth == 8 {
                assert_eq!(owner(&app, "Cmd+`").as_deref(), Some("channel.target.composite"));
                assert_eq!(owner(&app, "Cmd+Alt+`").as_deref(), Some("select.loadLuminosity"));
            }
        }
    }
}
#[test]
fn mask_shortcut_remains_available_outside_rgb_and_legacy_scope() {
    for mode in ["rgb", "cmyk", "lab", "gray"] {
        for depth in [8, 16, 32] {
            let mut app = new_app(mode, depth);
            let layer = app.session.active().unwrap().active_layer.unwrap();
            app.session
                .edit("mask", |doc, _| {
                    doc.layer_mut(layer).unwrap().mask = Some(imagenor_doc::LayerMask::reveal_all());
                    Ok(())
                })
                .unwrap();
            dispatch(&mut app, vec![event(Key::Backslash, Modifiers::COMMAND)]);
            assert!(app.ui.mask_target, "{mode}/{depth}");
            assert_eq!(app.session.active().unwrap().channel_view.target, ChannelTarget::LayerMask);
            assert_eq!(crate::shortcut_dispatch::legacy_channel_layout(&app).is_some(), mode == "rgb");
            dispatch(&mut app, vec![event(Key::Num1, Modifiers::COMMAND)]);
            assert_eq!(app.session.active().unwrap().channel_view.target, if mode == "rgb" { ChannelTarget::Color(0) } else { ChannelTarget::LayerMask });
        }
    }
}
#[test]
fn explicit_main_alternate_and_cleared_bindings_win() {
    let mut app = new_app("rgb", 8);
    app.run("edit.keyboardShortcuts", json!({"set":{"view.fitOnScreen":"Cmd+1"},"alternates":{"view.fitOnScreen":["Cmd+2"]},"allowUnknown":true})).unwrap();
    assert_eq!(owner(&app, "Cmd+1").as_deref(), Some("view.fitOnScreen"));
    assert_eq!(owner(&app, "Cmd+2").as_deref(), Some("view.fitOnScreen"));
    let mut cleared = new_app("rgb", 8);
    cleared.run("edit.keyboardShortcuts", json!({"set":{"channel.target.slot3":""},"allowUnknown":true})).unwrap();
    assert!(owner(&cleared, "Cmd+1").is_none());
    assert_eq!(owner(&cleared, "Cmd+2").as_deref(), Some("channel.target.slot4"));
    let mut assigned = new_app("rgb", 8);
    assigned.run("edit.keyboardShortcuts", json!({"set":{"channel.target.slot3":"Cmd+7"},"allowUnknown":true})).unwrap();
    assert_eq!(owner(&assigned, "Cmd+7").as_deref(), Some("channel.target.slot3"));
}
#[test]
fn document_switch_rebuilds_later_keys_without_replaying_earlier_ones() {
    let mut app = new_app("rgb", 8);
    app.run("file.new", json!({"width":16,"height":16,"mode":"gray"})).unwrap();
    app.run("edit.keyboardShortcuts", json!({"set":{"window.nextDocument":"F6"},"allowUnknown":true})).unwrap();
    dispatch(&mut app, vec![event(Key::F6, Modifiers::NONE), event(Key::Num1, Modifiers::COMMAND)]);
    assert_eq!(app.session.active().unwrap().doc.mode, imagenor_color::ColorMode::Rgb);
    assert_eq!(app.session.active().unwrap().channel_view.target, ChannelTarget::Color(0));
    app.run("channel.target.slot4", json!({})).unwrap();
    app.run("file.new", json!({"width":16,"height":16,"mode":"cmyk","depth":16})).unwrap();
    dispatch(&mut app, vec![event(Key::Backtick, Modifiers::COMMAND), event(Key::F6, Modifiers::NONE)]);
    assert_eq!(app.session.active().unwrap().channel_view.target, ChannelTarget::Color(1), "the earlier unmatched backtick wasn't replayed in RGB");
}
#[test]
fn faint_channel_load_warns_after_recording_selection_and_enables_extras() {
    let mut app = new_app("rgb", 8);
    app.run("edit.fill", json!({"color":"#404040"})).unwrap();
    app.ui.view.extras = false;
    dispatch(&mut app, vec![event(Key::Num1, Modifiers::COMMAND | Modifiers::ALT)]);
    assert!(app.session.active().unwrap().doc.selection.is_some());
    assert!(app.ui.view.extras);
    assert!(app.ui.dialogs.last().unwrap().fields["message"].as_str().unwrap().contains("50% selected"));
    app.session.execute("edit.undo", json!({})).unwrap();
    assert!(app.session.active().unwrap().doc.selection.is_none());
}
#[test]
fn staged_choice_cancel_confirm_and_wrong_type_are_atomic() {
    let mut app = new_app("rgb", 8);
    app.run("prefs.set", json!({"path":"useLegacyChannelShortcuts","value":false})).unwrap();
    let ctx = egui::Context::default();
    for confirm in [false, true] {
        let id = crate::menus::invoke(&mut app, &ctx, "edit.keyboardShortcuts", json!({})).unwrap()["dialog"].as_u64().unwrap();
        app.ui.dialog_mut(id).unwrap().fields.insert("legacyChannel".into(), json!(true));
        assert!(!app.session.prefs().use_legacy_channel_shortcuts);
        if confirm {
            crate::dialogs::confirm(&mut app, id).unwrap();
        } else {
            crate::dialogs::cancel(&mut app, id).unwrap();
        }
        assert_eq!(app.session.prefs().use_legacy_channel_shortcuts, confirm);
    }
    let id = crate::menus::invoke(&mut app, &ctx, "edit.keyboardShortcuts", json!({})).unwrap()["dialog"].as_u64().unwrap();
    let before = app.session.prefs().clone();
    app.ui.dialog_mut(id).unwrap().fields.insert("legacyChannel".into(), json!("yes"));
    app.ui.dialog_mut(id).unwrap().fields.insert("overrides".into(), json!({"file.new":"Cmd+Q"}));
    assert!(crate::dialogs::confirm(&mut app, id).is_err());
    assert_eq!(app.session.prefs(), &before);
}
#[test]
fn real_checkbox_stages_until_ok_and_cancel_discards_it() {
    use egui_kittest::kittest::Queryable;
    for confirm in [false, true] {
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400., 900.)).with_max_steps(64).build_eframe(|cc| {
            ImagenorApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = new_app("rgb", 8);
            app.run("prefs.set", json!({"path":"useLegacyChannelShortcuts","value":false})).unwrap();
            crate::menus::invoke(&mut app, &cc.egui_ctx, "edit.keyboardShortcuts", json!({})).unwrap();
            app
        });
        h.run_steps(4);
        h.get_by_label("Use Legacy Channel Shortcuts").click();
        h.run_steps(3);
        assert!(!h.state().session.prefs().use_legacy_channel_shortcuts);
        h.get_by_role_and_label(egui::accesskit::Role::Button, if confirm { "OK" } else { "Cancel" }).click();
        h.run_steps(4);
        assert_eq!(h.state().session.prefs().use_legacy_channel_shortcuts, confirm);
    }
}

#[test]
fn new_slot_commands_are_available_for_explicit_rebinding() {
    let app = new_app("rgb", 8);
    let rows = crate::prefs_ui::shortcut_items(&app);
    for n in 3..=11 {
        assert!(rows.iter().any(|row| row.0 == format!("channel.load.slot{n}")));
    }
    for n in [10, 11] {
        assert!(rows.iter().any(|row| row.0 == format!("channel.target.slot{n}")));
    }
}
