use super::*;
use egui_kittest::{Harness, kittest::Queryable};
#[test]
fn convert_filters_searchable_warning_reset_edits_the_preferences_draft_until_confirmed() {
    for apply_changes in [false, true] {
        let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
        let key = "layer.smartObjects.convertToLayers.smartFilters";
        app.session.edit_prefs(|prefs| {
            prefs.dialogs.insert(key.into(), json!({"skip":true,"retainFilters":false}));
            prefs.dialogs.insert("unrelated".into(), json!({"skip":true,"radius":5}));
        });
        let id = open_preferences(&mut app, "general");
        let mut fields = app.ui.dialog_mut(id).unwrap().fields.clone();
        fields.insert("__search".into(), json!("warning"));
        let mut h = Harness::builder().with_size(egui::vec2(1100., 850.)).build_ui_state(
            |ui, fields: &mut Map<String, Value>| {
                if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                    prefs_body(ui, fields, None);
                }
            },
            fields,
        );
        ImagenorApp::setup_context(&h.ctx, Default::default());
        h.run_steps(4);
        h.get_by_label("Reset All Warning Dialogs").click();
        h.run_steps(4);
        assert_eq!(h.state()["__resetWarnings"], true);
        assert_eq!(app.session.prefs().dialogs[key]["skip"], true, "the draft is not applied by a click");
        app.ui.dialog_mut(id).unwrap().fields = h.state().clone();
        assert!(preferences_changed(&app, h.state()));
        app.session.edit_prefs(|prefs| {
            prefs.dialogs.get_mut("unrelated").unwrap()["radius"] = json!(9);
        });
        if apply_changes {
            let result = apply(&mut app, id).unwrap();
            assert_eq!(result["warningsReset"], 1);
            assert_eq!(app.session.prefs().dialogs[key], json!({"skip":false,"retainFilters":false}));
            let applied = app.ui.dialog_mut(id).unwrap().fields.clone();
            assert!(!preferences_changed(&app, &applied));
        } else {
            crate::dialogs::cancel(&mut app, id).unwrap();
            assert_eq!(app.session.prefs().dialogs[key]["skip"], true);
        }
        assert_eq!(app.session.prefs().dialogs["unrelated"], json!({"skip":true,"radius":9}));
    }
}
