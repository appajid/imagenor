//! Native Undo/Redo of intermediate changes inside one coalesced type editing history state.
use crate::{EngineError, Result, Session};
use imagenor_doc::Document;
use imagenor_ops::LayerTarget;
use serde_json::{Value, json};
use std::sync::Arc;
type Entry = (String, Value);
#[derive(Clone, Debug)]
struct Back {
    doc: Arc<Document>,
    layers: LayerTarget,
    entry: Option<usize>,
    order: u64,
}
#[derive(Clone, Debug)]
struct Forward {
    doc: Arc<Document>,
    layers: LayerTarget,
    entry: Option<(usize, Entry)>,
    order: u64,
}
#[derive(Clone, Debug, Default)]
pub struct TypeSteps {
    key: Option<String>,
    back: Vec<Back>,
    forward: Vec<Forward>,
}
impl TypeSteps {
    pub(crate) fn note(&mut self, key: Option<&str>, coalesced: bool, before: &Arc<Document>, layers: LayerTarget, order: u64, limit: usize) -> bool {
        let Some(key) = key.filter(|key| key.starts_with("type-")) else {
            *self = Self::default();
            return false;
        };
        if !coalesced || self.key.as_deref() != Some(key) {
            *self = Self { key: Some(key.to_owned()), ..Default::default() };
            if !coalesced {
                return false;
            }
        }
        self.back.push(Back { doc: before.clone(), layers, entry: None, order });
        self.forward.clear();
        self.limit(limit);
        true
    }
    pub fn available(&self, key: &str, latest: Option<&str>) -> (usize, usize) {
        if self.key.as_deref() == Some(key) && latest == Some(key) { (self.back.len(), self.forward.len()) } else { (0, 0) }
    }
    pub(crate) fn documents(&self) -> impl Iterator<Item = &Document> {
        self.back.iter().map(|s| &*s.doc).chain(self.forward.iter().map(|s| &*s.doc))
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.back.is_empty() && self.forward.is_empty()
    }
    pub(crate) fn limit(&mut self, limit: usize) {
        while self.back.len().saturating_add(self.forward.len()) > limit.max(1) {
            self.discard_oldest();
        }
    }
    pub(crate) fn discard_oldest(&mut self) {
        if !self.back.is_empty() {
            self.back.remove(0);
        } else if !self.forward.is_empty() {
            self.forward.remove(0);
        }
    }
}
/// Release intermediate editor-only states when its UI session commits or cancels.
pub fn finish_session(s: &mut Session, document: imagenor_doc::DocId, key: &str) {
    for st in &mut s.docs {
        if st.doc.id == document && st.type_steps.key.as_deref() == Some(key) {
            st.type_steps = Default::default();
        }
    }
}

pub(crate) fn forget(s: &mut Session) {
    for doc in &mut s.docs {
        doc.type_steps = Default::default();
    }
    s.type_note = None;
}
impl Session {
    pub(crate) fn next_type_order(&mut self) -> u64 {
        if self.type_step_order == u64::MAX {
            forget(self);
            self.type_step_order = 0;
        }
        let order = self.type_step_order;
        self.type_step_order += 1;
        order
    }
}
/// A journal entry belongs to its exact edit, even when two documents use the same session key.
pub(crate) fn attach_entry(s: &mut Session, entry: Option<usize>) {
    if let Some((doc, order)) = s.type_note.take()
        && let Some(st) = s.docs.iter_mut().find(|st| st.doc.id == doc)
        && let Some(step) = st.type_steps.back.last_mut().filter(|step| step.order == order)
    {
        step.entry = entry;
    }
    for st in &mut s.docs {
        if st.coalesce.as_deref() != st.type_steps.key.as_deref() || !st.history.can_undo() {
            st.type_steps = Default::default();
        }
    }
}
/// Keep present indices and omitted-entry gaps aligned when a different document steps too.
/// The original edit order disambiguates two omitted entries occupying the same gap.
fn shift(s: &mut Session, at: usize, inserted: bool, order: u64) {
    for st in &mut s.docs {
        for step in &mut st.type_steps.back {
            if let Some(index) = &mut step.entry {
                if inserted && *index >= at {
                    *index += 1;
                } else if !inserted && *index > at {
                    *index -= 1;
                } else if !inserted && *index == at {
                    step.entry = None;
                }
            }
        }
        for step in &mut st.type_steps.forward {
            if let Some((gap, _)) = &mut step.entry {
                if inserted && (*gap > at || (*gap == at && order < step.order)) {
                    *gap += 1;
                } else if !inserted && *gap > at {
                    *gap -= 1;
                }
            }
        }
    }
}
fn bad(message: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: "type.editStep".into(), msg: message.into() }
}
fn replace(s: &mut Session, mut target: Arc<Document>, layers: LayerTarget) -> Result<()> {
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let damage = crate::layer_multi_cmds::step_damage(&st.doc, &target);
    if target.name != st.doc.name {
        Arc::make_mut(&mut target).name.clone_from(&st.doc.name);
    }
    st.doc = target;
    crate::restore_target(st, layers);
    let layers = st.layer_target();
    st.history.set_current_layers(layers);
    st.bump_revision(false);
    st.last_damage = damage;
    if damage.is_none_or(|rect| !rect.is_empty()) {
        s.subject_cache = Default::default();
        s.object_finder = Default::default();
    }
    Ok(())
}
fn edit_step(s: &mut Session, p: &Value) -> Result<Value> {
    let key = p.get("session").and_then(Value::as_str).ok_or_else(|| bad("session must be the editing session's coalesce key"))?;
    let redo = match p.get("direction") {
        None | Some(Value::Null) => false,
        Some(Value::String(v)) if v == "back" => false,
        Some(Value::String(v)) if v == "forward" => true,
        _ => return Err(bad("direction must be back or forward")),
    };
    if s.active_job().is_some() {
        return Err(EngineError::Other("the document is busy with a background job".into()));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (back, forward) = st.type_steps.available(key, st.coalesce.as_deref());
    if (if redo { forward } else { back }) == 0 {
        return Ok(json!({"stepped":false,"back":back,"forward":forward}));
    }
    let (current, layers) = (st.doc.clone(), st.layer_target());
    if redo {
        let step = s.active_mut().and_then(|st| st.type_steps.forward.pop()).ok_or_else(|| bad("no forward step"))?;
        let entry = if let Some((at, entry)) = step.entry {
            let at = at.min(s.journal.len());
            s.journal.insert(at, entry);
            shift(s, at, true, step.order);
            Some(at)
        } else {
            None
        };
        replace(s, step.doc, step.layers)?;
        s.active_mut().ok_or(EngineError::NoDocument)?.type_steps.back.push(Back { doc: current, layers, entry, order: step.order });
    } else {
        let step = s.active_mut().and_then(|st| st.type_steps.back.pop()).ok_or_else(|| bad("no back step"))?;
        let start = s.actions.recording.map_or(0, |(start, _)| start);
        let entry = step.entry.filter(|at| *at >= start && *at < s.journal.len()).map(|at| {
            let entry = s.journal.remove(at);
            shift(s, at, false, step.order);
            (at, entry)
        });
        replace(s, step.doc, step.layers)?;
        s.active_mut().ok_or(EngineError::NoDocument)?.type_steps.forward.push(Forward { doc: current, layers, entry, order: step.order });
    }
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    st.trim_history();
    let (back, forward) = st.type_steps.available(key, st.coalesce.as_deref());
    Ok(json!({"stepped":true,"back":back,"forward":forward}))
}
pub fn specs() -> Vec<crate::commands::CommandSpec> {
    vec![crate::commands::CommandSpec {
        id: "type.editStep",
        label: "Undo Typing",
        menu: &[],
        shortcut: None,
        params: r#"{"session":str (open type-... coalesce key),"direction":"back|forward"="back"} → {"stepped":bool,"back":n,"forward":n}"#,
        enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
        journal: false,
        run: edit_step,
    }]
}
