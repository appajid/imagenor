use super::*;
fn fixture() -> (ImagenorApp, u64) {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":64,"height":48})).unwrap();
    let id = app.run("type.create", json!({"text":"A","size":12})).unwrap()["layer"].as_u64().unwrap();
    let document = app.session.active().unwrap().doc.id.0;
    app.ui.text_edit = Some(TextEdit {
        layer: id,
        document: Some(document),
        caret: 1,
        anchor: 1,
        session: "type-ui-test".into(),
        created: false,
        mask: false,
        dragging: false,
        resize: None,
        preedit: None,
    });
    (app, id)
}
fn text(app: &ImagenorApp, id: u64) -> String {
    current_text(app, LayerId(id)).unwrap()
}
#[test]
fn local_menu_undo_redo_tracks_unicode_caret_and_then_commits_whole_history() {
    let (mut app, id) = fixture();
    paste(&mut app, "क");
    paste(&mut app, "़");
    paste(&mut app, "🌿");
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text(&app, id), "Aक़");
    assert_eq!(app.ui.text_edit.as_ref().unwrap().caret, 3);
    assert_eq!(edit_steps::is_enabled(&app, "edit.redo"), Some(true));
    app.run("edit.redo", json!({})).unwrap();
    assert_eq!(text(&app, id), "Aक़🌿");
    commit(&mut app);
    assert!(app.ui.text_edit.is_none());
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text(&app, id), "A");
}
#[test]
fn hindi_composition_undo_then_commit_replaces_remaining_marked_span() {
    let (mut app, id) = fixture();
    ime_update(&mut app, "क", false);
    ime_update(&mut app, "क्ष", false);
    ime_update(&mut app, "क्षि", false);
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(text(&app, id), "Aक्ष");
    assert_eq!(app.ui.text_edit.as_ref().unwrap().preedit, Some((1, 3)));
    ime_update(&mut app, "क्षि", true);
    assert_eq!(text(&app, id), "Aक्षि");
    assert!(app.ui.text_edit.as_ref().unwrap().preedit.is_none());
}
#[test]
fn cancel_after_local_undo_restores_original_whole_session() {
    let (mut app, id) = fixture();
    paste(&mut app, "B");
    paste(&mut app, "C");
    app.run("edit.undo", json!({})).unwrap();
    cancel(&mut app);
    assert_eq!(text(&app, id), "A");
    assert!(app.ui.text_edit.is_none());
}
#[test]
fn original_undo_authorization_is_checked_before_translation() {
    let (mut app, id) = fixture();
    paste(&mut app, "B");
    paste(&mut app, "C");
    app.session.authorize = Some(|id, _| if id == "edit.undo" { Err(imagenor_engine::EngineError::Other("denied original undo".into())) } else { Ok(()) });
    assert!(app.run("edit.undo", json!({})).is_err());
    assert_eq!(text(&app, id), "ABC");
    assert_eq!(edit_steps::is_enabled(&app, "edit.undo"), Some(false));
}
#[test]
fn unrelated_home_document_does_not_translate_local_steps() {
    let (mut app, id) = fixture();
    paste(&mut app, "B");
    paste(&mut app, "C");
    app.run("file.new", json!({"width":32,"height":32})).unwrap();
    assert_eq!(edit_steps::is_enabled(&app, "edit.undo"), None);
    app.session.set_active(0);
    assert_eq!(text(&app, id), "ABC");
}
#[test]
fn real_command_z_shift_z_and_menu_redo_use_local_typing_steps() {
    let (mut app, id) = fixture();
    paste(&mut app, "B");
    paste(&mut app, "C");
    let ctx = egui::Context::default();
    let press = |app: &mut ImagenorApp, mods| {
        ctx.begin_pass(egui::RawInput {
            events: vec![
                egui::Event::ModifiersChanged(mods),
                egui::Event::Key { key: egui::Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: mods },
            ],
            ..Default::default()
        });
        crate::shortcuts::handle(app, &ctx);
        ctx.end_pass().textures_delta.clear();
    };
    press(&mut app, egui::Modifiers::COMMAND);
    assert_eq!(text(&app, id), "AB");
    assert!(crate::menus::is_enabled(&app, "edit.redo"));
    crate::menus::invoke(&mut app, &ctx, "edit.redo", json!({})).unwrap();
    assert_eq!(text(&app, id), "ABC");
    press(&mut app, egui::Modifiers::COMMAND);
    press(&mut app, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
    assert_eq!(text(&app, id), "ABC");
}
#[test]
fn immediate_undo_of_new_type_removes_creation_and_cancel_drops_all_local_steps() {
    for typed in [false, true] {
        let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":160,"height":100})).unwrap();
        app.sync_views();
        app.ui.tool = crate::state::Tool::Type;
        pointer_up(&mut app, [25., 45.], [25., 45.]);
        let id = app.ui.text_edit.as_ref().unwrap().layer;
        if typed {
            paste(&mut app, "हिन्दी");
            paste(&mut app, " मराठी");
            app.run("edit.undo", json!({})).unwrap();
            cancel(&mut app);
        } else {
            app.run("edit.undo", json!({})).unwrap();
            commit(&mut app);
        }
        assert!(app.session.active().unwrap().doc.layer(LayerId(id)).is_none());
        assert!(app.ui.text_edit.is_none());
    }
}
#[test]
fn style_only_local_steps_preserve_selection_and_native_cmyk_clipboard_runs() {
    let (mut app, id) = fixture();
    paste(&mut app, "क़");
    let style = imagenor_doc::text::CharStyle {
        color: imagenor_color::Color { mode: imagenor_color::ColorMode::Cmyk, c: [0.75, 0.25, 0.1, 0.05], alpha: 0.65 },
        language: Some("hi-IN".into()),
        ..Default::default()
    };
    app.run("type.edit", json!({"layer":id,"runs":[{"start":1,"end":3,"characterStyle":style}],"coalesce":"type-ui-test"})).unwrap();
    {
        let ed = app.ui.text_edit.as_mut().unwrap();
        ed.anchor = 1;
        ed.caret = 3;
    }
    app.run("edit.undo", json!({})).unwrap();
    let ed = app.ui.text_edit.as_ref().unwrap();
    assert_eq!((ed.anchor, ed.caret), (1, 3));
    app.run("edit.redo", json!({})).unwrap();
    let ctx = egui::Context::default();
    copy_selection(&mut app, &ctx).unwrap();
    let clip = app.ui.styled_text_clipboard.as_ref().unwrap();
    assert_eq!(clip.text, "क़");
    assert_eq!(clip.runs[0].1.color, style.color);
}
