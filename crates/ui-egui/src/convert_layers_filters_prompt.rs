//! Native Convert to Layers question; only menu clicks without explicit params ask.
use crate::{ImagenorApp, state::DialogKind};
use imagenor_doc::LayerContent;
use serde_json::{Map, Value, json};
const MARK: &str = "__convertLayersFiltersPrompt";
const COMMAND: &str = "layer.smartObjects.convertToLayers";
pub(crate) const PREF: &str = "layer.smartObjects.convertToLayers.smartFilters";
pub(crate) fn owns(fields: &Map<String, Value>) -> bool {
    fields.contains_key(MARK)
}
fn target(app: &ImagenorApp) -> Option<(u64, u64, u64)> {
    let st = app.session.active()?;
    let layer = st.active_layer?;
    matches!(&st.doc.layer(layer)?.content,LayerContent::Smart(sm) if !sm.smart_filters.is_empty()).then_some((st.doc.id.0, layer.0, st.revision))
}
fn report(app: &mut ImagenorApp, retain: bool, reply: &Value) -> bool {
    let count = reply["discardedSmartFilters"].as_u64().unwrap_or(0);
    if !retain || count == 0 {
        return false;
    }
    app.ui.status = format!("Converted to layers. Smart filters that could not be kept were discarded: {count}");
    app.ui.status_error = true;
    true
}
pub(crate) fn intercept(app: &mut ImagenorApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != COMMAND || !(params.is_null() || params.as_object().is_some_and(|o| o.is_empty())) {
        return None;
    }
    let (document, layer, revision) = target(app)?;
    let pref = app.session.prefs().dialogs.get(PREF);
    if pref.and_then(|p| p["skip"].as_bool()) == Some(true) {
        let retain = pref.and_then(|p| p["retainFilters"].as_bool()).unwrap_or(true);
        return Some(app.run(COMMAND, json!({"layer":layer,"retainFilters":retain})).inspect(|reply| {
            report(app, retain, reply);
        }));
    }
    if let Some(dialog) = app.ui.dialogs.iter().find(|d| owns(&d.fields)) {
        return Some(Ok(json!({"dialog":dialog.id,"confirmationPending":true})));
    }
    let fields=json!({MARK:true,"__command":COMMAND,"__label":"Convert to Layers","document":document,"layer":layer,"revision":revision,"retainFilters":true,"skip":false}).as_object().cloned().unwrap_or_default();
    let dialog = app.ui.open_dialog(DialogKind::Command, fields);
    Some(Ok(json!({"dialog":dialog,"confirmationPending":true})))
}
pub(crate) fn body(ui: &mut egui::Ui, fields: &mut Map<String, Value>) {
    ui.label("Keep the smart filters? Yes applies them to the pixels of a single converted layer; No discards them. Filters on several source layers cannot be kept.");
    let mut skip = fields.get("skip").and_then(Value::as_bool).unwrap_or(false);
    ui.checkbox(&mut skip, "Don't show again");
    fields.insert("skip".into(), json!(skip));
}
pub(crate) fn validate(app: &ImagenorApp, fields: &Map<String, Value>) -> Result<(), String> {
    let current = target(app).ok_or("The smart object is no longer available")?;
    if fields.get("document").and_then(Value::as_u64) != Some(current.0)
        || fields.get("layer").and_then(Value::as_u64) != Some(current.1)
        || fields.get("revision").and_then(Value::as_u64) != Some(current.2)
    {
        return Err("The smart object changed. Choose Convert to Layers again.".into());
    }
    for key in ["retainFilters", "skip"] {
        if fields.get(key).and_then(Value::as_bool).is_none() {
            return Err(format!("{key} must be true or false"));
        }
    }
    Ok(())
}
pub(crate) fn confirm(app: &mut ImagenorApp, fields: &Map<String, Value>) -> Result<Value, String> {
    validate(app, fields)?;
    let retain = fields.get("retainFilters").and_then(Value::as_bool) == Some(true);
    let mut reply = app.run(COMMAND, json!({"layer":fields.get("layer"),"retainFilters":retain}))?;
    let save = if fields.get("skip").and_then(Value::as_bool) == Some(true) {
        app.session.edit_prefs(|prefs| {
            prefs.dialogs.insert(PREF.into(), json!({"skip":true,"retainFilters":retain}));
        });
        crate::prefs_ui::save_preferences(app)
    } else {
        Ok(())
    };
    let reported = report(app, retain, &reply);
    if let Err(error) = save {
        let message = format!("The preference could not be saved: {error}");
        app.ui.status = if reported { format!("{} {message}", app.ui.status) } else { message };
        app.ui.status_error = true;
        reply["preferenceWarning"] = json!(error);
    }
    Ok(reply)
}
#[cfg(test)]
#[path = "convert_layers_filters_priority_ui_tests.rs"]
mod convert_layers_filters_priority_ui_tests;
