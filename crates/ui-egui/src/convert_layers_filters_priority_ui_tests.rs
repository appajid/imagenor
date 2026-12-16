use super::*;
use crate::{ImagenorApp, Services, dialogs};
use imagenor_doc::LayerContent;
use serde_json::json;
fn fixture(layers: usize, filtered: bool, services: Services) -> ImagenorApp {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), services);
    app.background_jobs = false;
    app.run("file.new", json!({"width":48,"height":32,"background":"transparent"})).unwrap();
    let mut ids = Vec::new();
    for i in 0..layers {
        let id = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        ids.push(id);
        let x = 4 + 20 * i as i32;
        app.run("select.rect", json!({"x":x,"y":8,"width":12,"height":16})).unwrap();
        app.run("edit.fill", json!({"color":"#ff0000"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    }
    for (i, id) in ids.iter().enumerate() {
        app.run("layer.select", json!({"layer":id,"mode":if i==0 {"replace"} else {"add"}})).unwrap();
    }
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    if filtered {
        app.run("filter.blur.gaussianBlur", json!({"radius":3})).unwrap();
    }
    app
}
fn menu(app: &mut ImagenorApp, ctx: &egui::Context) -> Value {
    crate::menus::invoke(app, ctx, COMMAND, json!({})).unwrap()
}
fn ask(app: &mut ImagenorApp) -> u64 {
    menu(app, &egui::Context::default())["dialog"].as_u64().unwrap()
}
fn flat(app: &ImagenorApp) -> Vec<[f32; 4]> {
    imagenor_compose::flatten(&app.session.active().unwrap().doc).px
}
fn diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0., f32::max)
}
fn smart(app: &ImagenorApp) -> bool {
    app.session.active().unwrap().doc.walk().into_iter().any(|(_, _, l)| matches!(&l.content, LayerContent::Smart(_)))
}
fn answer(app: &mut ImagenorApp, id: u64, retain: bool, skip: bool) -> Value {
    let fields = &mut app.ui.dialog_mut(id).unwrap().fields;
    fields.insert("retainFilters".into(), json!(retain));
    fields.insert("skip".into(), json!(skip));
    dialogs::confirm(app, id).unwrap()
}
#[test]
fn convert_filters_cancel_and_stale_confirmation_never_edit_or_remember() {
    let mut app = fixture(1, true, Default::default());
    let before = app.session.active().unwrap().doc.clone();
    let id = ask(&mut app);
    assert_eq!(app.ui.dialog_mut(id).unwrap().fields["skip"], false);
    dialogs::cancel(&mut app, id).unwrap();
    assert_eq!(*app.session.active().unwrap().doc, *before);
    assert!(!app.session.prefs().dialogs.contains_key(PREF));
    let id = ask(&mut app);
    app.run("file.new", json!({"width":8,"height":8})).unwrap();
    assert!(dialogs::confirm(&mut app, id).is_err());
    assert!(app.ui.dialogs.iter().any(|d| d.id == id));
    assert!(!app.session.prefs().dialogs.contains_key(PREF));
}
#[test]
fn convert_filters_yes_and_no_are_one_undo_step_and_keep_or_drop_the_look() {
    for retain in [false, true] {
        let mut app = fixture(1, true, Default::default());
        let before = flat(&app);
        let steps = app.session.active().unwrap().history.past_len();
        let id = ask(&mut app);
        let reply = answer(&mut app, id, retain, false);
        assert!(!smart(&app));
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
        assert_eq!(reply["discardedSmartFilters"], if retain { 0 } else { 1 });
        let change = diff(&flat(&app), &before);
        if retain {
            assert!(change < 2e-6);
        } else {
            assert!(change > 0.1);
        }
        app.run("edit.undo", json!({})).unwrap();
        assert!(smart(&app));
        assert!(diff(&flat(&app), &before) < 2e-6);
    }
}
#[test]
fn convert_filters_unfiltered_and_explicit_engine_routes_do_not_ask() {
    let mut app = fixture(1, false, Default::default());
    menu(&mut app, &egui::Context::default());
    assert!(!smart(&app));
    assert!(app.ui.dialogs.is_empty());
    for (method, params, asks) in
        [("ui.menu.invoke", None, true), ("engine.execute", None, false), ("ui.menu.invoke", Some(json!({"retainFilters":true})), false)]
    {
        let mut app = fixture(1, true, Default::default());
        let mut fields = json!({"id":COMMAND});
        if let Some(params) = params {
            fields["params"] = params;
        }
        let (request, _) = crate::control::ControlRequest::new(method, fields);
        let crate::control::Outcome::Done(reply) = crate::control::handle(&mut app, &egui::Context::default(), &request) else { panic!("immediate reply") };
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(smart(&app), asks);
        assert_eq!(!app.ui.dialogs.is_empty(), asks);
    }
}
#[test]
fn convert_filters_remembered_no_persists_and_warning_reset_asks_again() {
    let writes = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let copy = writes.clone();
    let mut app = fixture(
        1,
        true,
        Services {
            save_prefs: Some(Box::new(move |_| {
                copy.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(())
            })),
            ..Default::default()
        },
    );
    let before = flat(&app);
    let id = ask(&mut app);
    answer(&mut app, id, false, true);
    assert_eq!(writes.load(std::sync::atomic::Ordering::Relaxed), 1);
    assert_eq!(app.session.prefs().dialogs[PREF]["retainFilters"], false);
    app.run("edit.undo", json!({})).unwrap();
    menu(&mut app, &egui::Context::default());
    assert!(app.ui.dialogs.is_empty());
    assert!(diff(&flat(&app), &before) > 0.1);
    app.run("edit.undo", json!({})).unwrap();
    app.run(imagenor_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    let id = ask(&mut app);
    assert!(app.ui.dialog_mut(id).is_some());
}
#[test]
fn convert_filters_yes_reports_unretained_multi_source_filters_after_failed_preference_save() {
    let mut app = fixture(2, true, Services { save_prefs: Some(Box::new(|_| Err("synthetic disk failure".into()))), ..Default::default() });
    let id = ask(&mut app);
    let reply = answer(&mut app, id, true, true);
    assert!(!smart(&app));
    assert_eq!(reply["discardedSmartFilters"], 1);
    assert_eq!(reply["preferenceWarning"], "synthetic disk failure");
    assert!(app.ui.status_error);
    assert!(app.ui.status.contains("discarded: 1"));
    assert!(app.ui.status.contains("synthetic disk failure"));
    assert!(app.ui.dialogs.is_empty());
}
#[test]
fn convert_filters_failed_conversion_retains_question_and_never_remembers_answer() {
    let mut app = fixture(1, true, Default::default());
    app.session
        .edit("unavailable source fixture", |doc, id| {
            let LayerContent::Smart(sm) = &mut doc.layer_mut(id.unwrap()).unwrap().content else { panic!() };
            sm.source = imagenor_doc::SmartSource::Embedded { file_name: "bad.ignr".into(), bytes: std::sync::Arc::new(vec![0, 1, 2]) };
            Ok(())
        })
        .unwrap();
    let before = app.session.active().unwrap().doc.clone();
    let id = ask(&mut app);
    app.ui.dialog_mut(id).unwrap().fields.insert("skip".into(), json!(true));
    assert!(dialogs::confirm(&mut app, id).is_err());
    assert!(app.ui.dialog_mut(id).is_some());
    assert_eq!(*app.session.active().unwrap().doc, *before);
    assert!(!app.session.prefs().dialogs.contains_key(PREF));
}
#[test]
fn convert_filters_real_yes_no_and_escape_controls_follow_the_question() {
    use egui_kittest::{Harness, kittest::Queryable};
    for action in ["Yes", "No", "Enter", "Escape"] {
        let mut h = Harness::builder().with_size(egui::vec2(1100., 850.)).with_max_steps(64).build_eframe(|cc| {
            ImagenorApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = fixture(1, true, Default::default());
            menu(&mut app, &cc.egui_ctx);
            app
        });
        h.run_steps(4);
        let before = flat(h.state());
        let _ = h.get_by_label("Don't show again");
        if action == "Escape" {
            h.key_press(egui::Key::Escape);
        } else if action == "Enter" {
            h.key_press(egui::Key::Enter);
        } else {
            h.get_by_label(action).click();
        }
        h.run_steps(4);
        assert!(h.state().ui.dialogs.is_empty());
        assert_eq!(smart(h.state()), action == "Escape");
        let change = diff(&flat(h.state()), &before);
        if action == "No" {
            assert!(change > 0.1);
        } else {
            assert!(change < 2e-6);
        }
    }
}
