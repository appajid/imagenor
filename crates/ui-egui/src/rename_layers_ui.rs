//! Rename a captured set of layers through the existing native command dialog.
use crate::{ImagenorApp, state::DialogKind};
use serde_json::{Map, Value, json};

const MARK: &str = "__renameLayers";
pub(crate) fn owns(fields: &Map<String, Value>) -> bool {
    fields.contains_key(MARK)
}

pub(crate) fn open(app: &mut ImagenorApp) -> Option<u64> {
    let st = app.session.active()?;
    let selected = st.selected_layers();
    let mut rows: Vec<_> = st.doc.walk().into_iter().filter(|(_, _, layer)| selected.contains(&layer.id)).collect();
    rows.sort_by_key(|(path, _, _)| path.iter().map(|i| std::cmp::Reverse(*i)).collect::<Vec<_>>());
    let layers: Vec<u64> = rows.iter().map(|(_, _, layer)| layer.id.0).collect();
    if layers.len() < 2 {
        return None;
    }
    let name = st.active_layer.and_then(|id| st.doc.layer(id)).map(|layer| layer.name.clone()).unwrap_or_default();
    let fields = json!({"__renameLayers": true, "__command": "layer.renameLayer", "__label": "Rename Layers", "__document": st.doc.id.0, "__layers": layers, "name": name, "number": false, "start": 1, "digits": 3}).as_object().cloned().unwrap_or_default();
    Some(app.ui.open_dialog(DialogKind::Command, fields))
}

pub(crate) fn validate(app: &ImagenorApp, fields: &Map<String, Value>) -> Result<(), String> {
    if app.session.active().map(|st| st.doc.id.0) != fields.get("__document").and_then(Value::as_u64) {
        return Err("The document changed. Open Rename Layers again.".into());
    }
    if fields.get("name").and_then(Value::as_str).is_none_or(|name| name.trim().is_empty()) {
        return Err("Enter a layer name.".into());
    }
    Ok(())
}

pub(crate) fn body(ui: &mut egui::Ui, fields: &mut Map<String, Value>) {
    let mut name = fields.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
    let mut number = fields.get("number").and_then(Value::as_bool).unwrap_or(false);
    egui::Grid::new("rename-layers-fields").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("Name:");
        ui.add(egui::TextEdit::singleline(&mut name).desired_width(260.0));
        ui.end_row();
        ui.label("");
        ui.checkbox(&mut number, "Number Layers");
        ui.end_row();
        for (key, label, default, min, max) in [("start", "Start At:", 1, 0, 999_999_999), ("digits", "Digits:", 3, 1, 9)] {
            let mut value = fields.get(key).and_then(Value::as_u64).unwrap_or(default);
            ui.label(label);
            ui.add_enabled(number, egui::DragValue::new(&mut value).range(min..=max).speed(1));
            fields.insert(key.into(), json!(value));
            ui.end_row();
        }
    });
    fields.insert("name".into(), json!(name));
    fields.insert("number".into(), json!(number));
}

pub(crate) fn confirm(app: &mut ImagenorApp, fields: &Map<String, Value>) -> Result<Value, String> {
    validate(app, fields)?;
    app.run("layer.renameLayer", json!({"layers": fields.get("__layers"), "name": fields.get("name"), "number": fields.get("number"), "start": fields.get("start"), "digits": fields.get("digits")}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> ImagenorApp {
        let mut app = ImagenorApp::new(imagenor_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
        let first = app.run("layer.new.layer", json!({"name": "Bottom"})).unwrap()["layer"].as_u64().unwrap();
        app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
        app.run("layer.select", json!({"layer": first, "mode": "add"})).unwrap();
        app
    }

    #[test]
    fn cancel_is_inert_and_numbering_follows_panel_order_as_one_step() {
        let mut app = app();
        let before = app.session.active().unwrap().doc.clone();
        let steps = app.session.active().unwrap().history.past_len();
        let id = open(&mut app).unwrap();
        crate::dialogs::cancel(&mut app, id).unwrap();
        assert_eq!(*app.session.active().unwrap().doc, *before);
        let id = open(&mut app).unwrap();
        let fields = &mut app.ui.dialog_mut(id).unwrap().fields;
        fields.insert("name".into(), json!("Frame"));
        fields.insert("number".into(), json!(true));
        crate::dialogs::confirm(&mut app, id).unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(st.doc.layers.last().unwrap().name, "Frame 001");
        assert_eq!(st.doc.layers[1].name, "Frame 002");
        assert_eq!(st.history.past_len(), steps + 1);
        app.session.undo();
        assert_eq!(*app.session.active().unwrap().doc, *before);
    }

    #[test]
    fn another_active_document_cannot_receive_the_captured_ids() {
        let mut app = app();
        let id = open(&mut app).unwrap();
        app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
        let before = app.session.active().unwrap().doc.clone();
        assert!(crate::dialogs::confirm(&mut app, id).is_err());
        assert_eq!(*app.session.active().unwrap().doc, *before);
    }
}
