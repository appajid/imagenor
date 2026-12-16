//! UI Undo/Redo steps through an open native type edit before falling back to whole history.
use super::{ImagenorApp, LayerId, TextEdit, current_text};
use serde_json::{Value, json};
fn direction(id: &str) -> Option<&'static str> {
    match id {
        "edit.undo" => Some("back"),
        "edit.redo" => Some("forward"),
        _ => None,
    }
}
fn has_step(app: &ImagenorApp, id: &str) -> bool {
    let (Some(ed), Some(st)) = (app.ui.text_edit.as_ref(), app.session.active()) else { return false };
    if app.session.active_job().is_some() || ed.document.is_some_and(|doc| doc != st.doc.id.0) {
        return false;
    }
    let (back, forward) = st.type_steps.available(&ed.session, st.coalesce.as_deref());
    match direction(id) {
        Some("back") => back > 0,
        Some(_) => forward > 0,
        None => false,
    }
}
pub(crate) fn is_enabled(app: &ImagenorApp, id: &str) -> Option<bool> {
    has_step(app, id).then(|| app.session.authorize.is_none_or(|allow| allow(id, &json!({})).is_ok()))
}
pub(crate) fn intercept(app: &mut ImagenorApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    let direction = direction(id)?;
    if !has_step(app, id) {
        return None;
    }
    if let Some(allow) = app.session.authorize
        && let Err(error) = allow(id, params)
    {
        return Some(Err(error.to_string()));
    }
    crate::type_transform::cancel_drag(app);
    let ed = app.ui.text_edit.as_ref()?;
    let (layer, session) = (LayerId(ed.layer), ed.session.clone());
    let document = app.session.active()?.doc.id;
    let before = current_text(app, layer).unwrap_or_default();
    let result = app.run("type.editStep", json!({"session":session,"direction":direction}));
    if result.is_err() || app.session.active().is_none_or(|st| st.doc.id != document) {
        return Some(result);
    }
    let after = current_text(app, layer).unwrap_or_default();
    if before != after
        && let Some(ed) = app.ui.text_edit.as_mut().filter(|ed| ed.layer == layer.0 && ed.session == session)
    {
        let n = after.chars().count();
        if let Some((start, len)) = ed.preedit {
            let delta = n as isize - before.chars().count() as isize;
            let start = start.min(n);
            ed.preedit = Some((start, len.saturating_add_signed(delta).min(n - start)));
        }
        ed.caret = changed_end(&before, &after);
        ed.anchor = ed.caret;
    }
    Some(result)
}
pub(crate) fn finish(app: &mut ImagenorApp, ed: &TextEdit) {
    if let Some(document) = ed.document.or_else(|| app.session.active().map(|st| st.doc.id.0)) {
        imagenor_engine::type_edit_steps::finish_session(&mut app.session, imagenor_doc::DocId(document), &ed.session);
    }
}
fn changed_end(before: &str, after: &str) -> usize {
    let (before, after): (Vec<char>, Vec<char>) = (before.chars().collect(), after.chars().collect());
    let prefix = before.iter().zip(&after).take_while(|(a, b)| a == b).count();
    let suffix = before[prefix..].iter().rev().zip(after[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
    after.len() - suffix
}
