//! A solid-colour shape layer's thumbnail (or Layer › Layer Content Options…) opens the shared
//! Color Picker on the shape's fill, like Photoshop (#2812). The canvas previews a shallow
//! document snapshot; Cancel changes nothing and OK commits exactly one `shape.edit`.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use imagenor_color::Color;
use imagenor_doc::{DocId, Document, Fill, LayerContent, LayerId};
use serde_json::{Map, Value, json};

use crate::{ImagenorApp, color_picker_ui};

const COMMAND: &str = "shape.edit";
const MARKER: &str = "__shapeFill";

pub(crate) struct Preview {
    document: DocId,
    revision: u64,
    dialog: u64,
    layer: LayerId,
    color: Color,
    shown: Arc<Document>,
    key: u64,
}

/// The solid fill colour of shape layer `layer`, if it has one (not a gradient, pattern or none).
fn solid_fill(doc: &Document, layer: LayerId) -> Option<Color> {
    match &doc.layer(layer)?.content {
        LayerContent::Shape(sh) => match sh.fill {
            Some(Fill::Solid(c)) => Some(c),
            _ => None,
        },
        _ => None,
    }
}

/// Opens the picker for the active layer when it is a shape filled with a solid colour.
pub(crate) fn open(app: &mut ImagenorApp) -> Option<u64> {
    let st = app.session.active()?;
    let layer = st.active_layer?;
    let color = solid_fill(&st.doc, layer)?;
    let params = json!({"layer": layer.0, "document": st.doc.id.0});
    let id = color_picker_ui::open_for_command(app, "Color Picker (Solid Color)", color_picker_ui::document_color_rgb(app, color), COMMAND, params);
    if let Some(d) = app.ui.dialog_mut(id) {
        d.fields.insert(MARKER.into(), json!(true));
        if color.mode == imagenor_color::ColorMode::Cmyk {
            let rgb = color_picker_ui::parse_hex(d.fields["color"].as_str()?).unwrap_or_default();
            color_picker_ui::seed_native(&mut d.fields, color.c, rgb);
        }
    }
    Some(id)
}

pub(crate) fn owns(f: &Map<String, Value>) -> bool {
    f.get(MARKER).and_then(Value::as_bool) == Some(true)
}

/// The target layer and its current fill, unless the dialog is stale (another document is
/// active, or the layer is gone or no longer a solid-colour shape).
fn target(app: &ImagenorApp, f: &Map<String, Value>, idx: usize) -> Result<(LayerId, Color), String> {
    let params = f.get("__params").ok_or("missing shape fill target")?;
    let st = app.session.documents().get(idx).ok_or("no document open")?;
    if params.get("document").and_then(Value::as_u64) != Some(st.doc.id.0) {
        return Err("the target document is no longer active".into());
    }
    let layer = LayerId(params.get("layer").and_then(Value::as_u64).ok_or("missing shape layer")?);
    let original = solid_fill(&st.doc, layer).ok_or("the target shape layer no longer has a solid colour fill")?;
    Ok((layer, original))
}

/// OK: one `shape.edit` with the new fill; an unchanged colour keeps the stored one as it is.
pub(crate) fn confirm(app: &mut ImagenorApp, f: &Map<String, Value>) -> Result<Value, String> {
    let idx = app.session.active_index().ok_or("no document open")?;
    let (layer, original) = target(app, f, idx)?;
    if color_picker_ui::color_unchanged(f) {
        return Ok(json!({"layer": layer.0, "unchanged": true}));
    }
    let color = color_picker_ui::native_picker_color(f, original, app.session.active().ok_or("no document")?.doc.mode).ok_or("not a colour")?;
    app.run(COMMAND, json!({"layer": layer.0, "fill": color}))
}

/// The canvas preview while the picker is open: the document with the shape re-rendered in the
/// picked colour, cached per dialog, revision and colour.
pub(crate) fn display_doc(app: &mut ImagenorApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let Some(d) = app.ui.dialogs.iter().rev().find(|d| owns(&d.fields)) else {
        app.shape_fill_preview = None;
        return None;
    };
    if color_picker_ui::color_unchanged(&d.fields) {
        return None;
    }
    let (layer, original) = target(app, &d.fields, idx).ok()?;
    let color = color_picker_ui::native_picker_color(&d.fields, original, app.session.documents().get(idx)?.doc.mode)?;
    let st = app.session.documents().get(idx)?;
    if let Some(p) = &app.shape_fill_preview
        && p.document == st.doc.id
        && p.revision == st.revision
        && p.dialog == d.id
        && p.layer == layer
        && p.color == color
    {
        return Some((p.shown.clone(), p.key));
    }
    let mut doc = (*st.doc).clone();
    if let LayerContent::Shape(sh) = &mut doc.layer_mut(layer)?.content {
        sh.fill = Some(Fill::Solid(color));
        imagenor_engine::vector_cmds::refresh_shape(&st.doc, sh);
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (st.doc.id.0, st.revision, d.id, layer.0).hash(&mut hash);
    color.mode.hash(&mut hash);
    for component in color.c.into_iter().chain([color.alpha]) {
        component.to_bits().hash(&mut hash);
    }
    let key = (1 << 46) | (hash.finish() & ((1 << 40) - 1));
    let shown = Arc::new(imagenor_engine::mode_cmds::display_document(&doc).unwrap_or(doc));
    app.shape_fill_preview = Some(Preview { document: st.doc.id, revision: st.revision, dialog: d.id, layer, color, shown: shown.clone(), key });
    Some((shown, key))
}

#[cfg(test)]
mod tests;
