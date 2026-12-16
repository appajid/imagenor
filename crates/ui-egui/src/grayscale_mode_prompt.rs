//! Native, transactional Grayscale mode questions for the menu path.
use crate::{ImagenorApp, state::DialogKind};
use imagenor_doc::ColorMode;
use serde_json::{Map, Value, json};
const MARK: &str = "__grayscalePrompt";
const COMMAND: &str = "image.mode.grayscale";
const PREF: &str = "image.mode.grayscale.discard";

pub(crate) fn owns(fields: &Map<String, Value>) -> bool {
    fields.contains_key(MARK)
}
pub(crate) fn is_flatten(fields: &Map<String, Value>) -> bool {
    fields.get("step").and_then(Value::as_str) == Some("flatten")
}
fn skip(app: &ImagenorApp) -> bool {
    app.session.prefs().dialogs.get(PREF).and_then(|v| v.get("skip")).and_then(Value::as_bool) == Some(true)
}
fn open(app: &mut ImagenorApp, mut fields: Map<String, Value>, flatten_question: bool) -> Value {
    fields.insert("step".into(), json!(if flatten_question { "flatten" } else { "discard" }));
    let id = app.ui.open_dialog(DialogKind::Command, fields);
    json!({"dialog":id,"confirmationPending":true})
}
pub(crate) fn intercept(app: &mut ImagenorApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id != COMMAND || !(params.is_null() || params.as_object().is_some_and(|object| object.is_empty())) {
        return None;
    }
    let state = app.session.active()?;
    if !matches!(state.doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab | ColorMode::Indexed) {
        return None;
    }
    let layered = state.doc.layers.len() > 1;
    if !layered && skip(app) {
        return None;
    }
    if app.ui.dialogs.iter().any(|d| owns(&d.fields)) {
        return Some(Ok(json!({"confirmationPending":true})));
    }
    let fields = json!({MARK:true,"__command":COMMAND,"__label":"Imagenor","document":state.doc.id.0,"revision":state.revision,
        "fromRgb":state.doc.mode==ColorMode::Rgb,"flatten":true,"skip":false})
    .as_object()
    .cloned()
    .unwrap_or_default();
    Some(Ok(open(app, fields, layered)))
}
pub(crate) fn body(ui: &mut egui::Ui, fields: &mut Map<String, Value>) {
    if is_flatten(fields) {
        ui.label("Changing the mode can change how the layers look. Flatten the image before changing the mode?");
    } else {
        ui.label(if fields.get("fromRgb").and_then(Value::as_bool) == Some(true) {
            "Discard the color information? Image > Adjustments > Black & White gives more control over the conversion."
        } else {
            "Discard the color information?"
        });
        let mut skip = fields.get("skip").and_then(Value::as_bool).unwrap_or(false);
        ui.checkbox(&mut skip, "Don't show again");
        fields.insert("skip".into(), json!(skip));
    }
}
pub(crate) fn ok_label(fields: &Map<String, Value>) -> &'static str {
    if is_flatten(fields) {
        "Flatten"
    } else if fields.get("fromRgb").and_then(Value::as_bool) == Some(true) {
        "Discard"
    } else {
        "OK"
    }
}
pub(crate) fn validate(app: &ImagenorApp, fields: &Map<String, Value>) -> Result<(), String> {
    let state = app.session.active().ok_or("The document is closed")?;
    if fields.get("document").and_then(Value::as_u64) != Some(state.doc.id.0) || fields.get("revision").and_then(Value::as_u64) != Some(state.revision) {
        return Err("The document changed. Choose the image mode again.".into());
    }
    Ok(())
}
pub(crate) fn confirm(app: &mut ImagenorApp, fields: &Map<String, Value>) -> Result<Value, String> {
    validate(app, fields)?;
    if is_flatten(fields) && !skip(app) {
        return Ok(open(app, fields.clone(), false));
    }
    let flatten = fields.get("flatten").and_then(Value::as_bool).unwrap_or(false);
    let result = app.run(COMMAND, json!({"flatten":flatten}))?;
    if !is_flatten(fields) && fields.get("skip").and_then(Value::as_bool) == Some(true) {
        app.session.prefs.edit(|prefs| {
            prefs.dialogs.insert(PREF.into(), json!({"skip":true}));
        });
    }
    Ok(result)
}

#[cfg(test)]
#[path = "grayscale_priority_ui_tests.rs"]
mod tests;
