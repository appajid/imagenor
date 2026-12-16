use super::*;
use crate::{Services, dialogs, menus};
fn app(layered: bool) -> ImagenorApp {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width":16,"height":12,"background":"white"})).unwrap();
    if layered {
        app.run("layer.new.layer", json!({"name":"Paint"})).unwrap();
        app.run("edit.fill", json!({"color":"#ff8800","opacity":50})).unwrap();
    }
    app
}
fn ask(app: &mut ImagenorApp) -> u64 {
    menus::invoke(app, &egui::Context::default(), COMMAND, json!({})).unwrap()["dialog"].as_u64().unwrap()
}
#[test]
fn flatten_and_discard_are_transactional_and_one_undo_step() {
    let mut app = app(true);
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    let id = ask(&mut app);
    assert!(is_flatten(&app.ui.dialog_mut(id).unwrap().fields));
    let id = dialogs::confirm(&mut app, id).unwrap()["dialog"].as_u64().unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Rgb);
    dialogs::confirm(&mut app, id).unwrap();
    let state = app.session.active().unwrap();
    assert_eq!(state.doc.mode, ColorMode::Grayscale);
    assert_eq!(state.doc.layers.len(), 1);
    assert_eq!(state.history.past_len(), history + 1);
    assert!(app.session.undo());
    assert_eq!(*app.session.active().unwrap().doc, *before);
}
#[test]
fn cancel_in_either_question_never_changes_document_or_skip_preference() {
    for second in [false, true] {
        let mut app = app(true);
        let before = app.session.active().unwrap().doc.clone();
        let mut id = ask(&mut app);
        if second {
            id = dialogs::confirm(&mut app, id).unwrap()["dialog"].as_u64().unwrap();
        }
        app.ui.dialog_mut(id).unwrap().fields.insert("skip".into(), json!(true));
        dialogs::cancel(&mut app, id).unwrap();
        assert_eq!(*app.session.active().unwrap().doc, *before);
        assert!(!skip(&app));
    }
}
#[test]
fn dont_flatten_retains_layers_and_skip_is_kept_only_after_success() {
    let mut app = app(true);
    let id = ask(&mut app);
    app.ui.dialog_mut(id).unwrap().fields.insert("flatten".into(), json!(false));
    let id = dialogs::confirm(&mut app, id).unwrap()["dialog"].as_u64().unwrap();
    app.ui.dialog_mut(id).unwrap().fields.insert("skip".into(), json!(true));
    dialogs::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.layers.len(), 2);
    assert!(skip(&app));
    app.session.undo();
    let id = ask(&mut app);
    assert!(is_flatten(&app.ui.dialog_mut(id).unwrap().fields));
    dialogs::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Grayscale);
}
#[test]
fn changed_document_refuses_stale_confirmation_and_scripts_remain_direct() {
    let mut app = app(false);
    let id = ask(&mut app);
    app.run("file.new", json!({"width":8,"height":8})).unwrap();
    assert!(dialogs::confirm(&mut app, id).is_err());
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Rgb);
    dialogs::cancel(&mut app, id).unwrap();
    app.run(COMMAND, json!({})).unwrap();
    assert!(app.ui.dialogs.is_empty());
    assert_eq!(app.session.active().unwrap().doc.mode, ColorMode::Grayscale);
}
#[test]
fn flatten_and_discard_buttons_are_visible_and_clickable() {
    use egui_kittest::{Harness, kittest::Queryable};
    let mut h = Harness::builder().with_size(egui::vec2(1100., 850.)).with_max_steps(64).build_eframe(|cc| {
        ImagenorApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = app(true);
        ask(&mut app);
        app
    });
    h.run_steps(4);
    h.get_by_label("Don't Flatten").click();
    h.run_steps(4);
    h.get_by_label("Discard").click();
    h.run_steps(4);
    assert_eq!(h.state().session.active().unwrap().doc.mode, ColorMode::Grayscale);
    assert_eq!(h.state().session.active().unwrap().doc.layers.len(), 2);
}

#[test]
fn refused_conversion_keeps_the_question_and_does_not_remember_skip() {
    let mut app = app(false);
    app.run("file.new", json!({"width":40000,"height":40000,"background":"transparent"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let id = ask(&mut app);
    let id = dialogs::confirm(&mut app, id).unwrap()["dialog"].as_u64().unwrap();
    app.ui.dialog_mut(id).unwrap().fields.insert("skip".into(), json!(true));
    assert!(dialogs::confirm(&mut app, id).is_err());
    assert!(app.ui.dialogs.iter().any(|dialog| dialog.id == id));
    assert_eq!(*app.session.active().unwrap().doc, *before);
    assert!(!skip(&app));
    dialogs::cancel(&mut app, id).unwrap();
}

#[test]
fn control_menu_click_asks_but_programmatic_engine_execution_stays_direct() {
    use crate::control::{ControlRequest, Outcome, handle};
    for (method, params, asks) in [("ui.menu.invoke", None, true), ("engine.execute", None, false), ("ui.menu.invoke", Some(json!({"flatten":false})), false)] {
        let mut app = app(false);
        let mut fields = json!({"id":COMMAND});
        if let Some(params) = params {
            fields["params"] = params;
        }
        let (request, _) = ControlRequest::new(method, fields);
        let Outcome::Done(reply) = handle(&mut app, &egui::Context::default(), &request) else { panic!("immediate reply") };
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(app.session.active().unwrap().doc.mode, if asks { ColorMode::Rgb } else { ColorMode::Grayscale });
        assert_eq!(!app.ui.dialogs.is_empty(), asks);
    }
}
