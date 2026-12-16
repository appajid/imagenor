//! Native filmstrip, settings selection and serialized RAW opening. No shared-SDK migration.
use super::*;
use crate::camera_raw_workspace::{Copied, Group, Item, MAX_ITEMS, Settings, Workspace};
use std::{collections::BTreeSet, sync::Arc};
const THUMB_SIDE: usize = 144;

struct Held {
    raw: RawOpen,
    revision: u64,
    base: Arc<Vec<[f32; 4]>>,
    size: (usize, usize),
    full_w: usize,
    display: Arc<imagenor_engine::display_color::CanvasDisplay>,
    curve: Option<Arc<Vec<[f32; 2]>>>,
    float: bool,
    texture: Option<TextureHandle>,
    rendered: Option<CameraRaw>,
    thumb_revision: u64,
    unsupported: Vec<String>,
    press_modifiers: Option<egui::Modifiers>,
}
pub(super) struct Filmstrip {
    held: Vec<Held>,
    model: Workspace,
}
impl Filmstrip {
    pub(super) fn describe(&self) -> Value {
        json!({"shown":self.model.shown(),"selected":self.model.selected(),"items":self.held.iter().zip(self.model.items()).map(|(h,i)|json!({"document":h.raw.document.0,"name":h.raw.name,"params":i.current.params,"demosaic":i.current.demosaic.id(),"thumbnailRevision":h.thumb_revision,"unsupportedSidecarSettings":h.unsupported})).collect::<Vec<_>>()})
    }
}

pub(super) fn admit_source(app: &ImagenorApp, document: imagenor_doc::DocId, encoded_bytes: usize) -> Result<(), String> {
    let active = app.camera_raw.as_ref().and_then(|d| d.filmstrip.as_ref());
    if active.is_some_and(|f| f.held.iter().any(|h| h.raw.document == document))
        || app.pending_raw_open.as_ref().is_some_and(|r| r.document == document)
        || app.pending_raw_opens.iter().any(|r| r.document == document)
    {
        return Ok(());
    }
    let count = active.map_or(0, |f| f.held.len())
        + usize::from(app.pending_raw_open.is_some())
        + app.pending_raw_opens.len()
        + app.raw_open_batch.as_ref().map_or(0, |p| p.queue.len() + usize::from(p.inflight.is_some()));
    if count >= MAX_ITEMS {
        return Err(format!("Camera Raw accepts at most {MAX_ITEMS} images at once"));
    }
    let mut encoded = encoded_bytes;
    for r in app.pending_raw_open.iter().chain(app.pending_raw_opens.iter()).chain(active.into_iter().flat_map(|f| f.held.iter().map(|h| &h.raw))) {
        encoded = encoded.saturating_add(r.bytes.as_ref().map_or(0, |b| b.len()));
    }
    if let Some(plan) = &app.raw_open_batch {
        for work in plan.queue.iter().chain(plan.inflight.iter()) {
            encoded = encoded.saturating_add(work.raw.bytes.as_ref().map_or(0, |b| b.len()));
        }
    }
    let documents = app.session.documents().iter().fold(0usize, |n, d| n.saturating_add(d.memory_bytes()));
    let budget = imagenor_engine::memory::physical_memory().unwrap_or(4 << 30).saturating_div(2).max(1 << 30);
    if encoded as u64 > 512 << 20 || (documents as u64).saturating_add(encoded as u64) > budget {
        return Err("Camera Raw's queued sources exceed its memory allowance; open a smaller set".into());
    }
    Ok(())
}
pub(super) fn enqueue(app: &mut ImagenorApp, raw: RawOpen) -> Result<(), String> {
    admit_source(app, raw.document, raw.bytes.as_ref().map_or(0, |b| b.len()))?;
    if app.pending_raw_open.as_ref().is_some_and(|r| r.document == raw.document)
        || app.pending_raw_opens.iter().any(|r| r.document == raw.document)
        || app.camera_raw.as_ref().and_then(|d| d.filmstrip.as_ref()).is_some_and(|f| f.held.iter().any(|h| h.raw.document == raw.document))
    {
        return Ok(());
    }
    if app.pending_raw_open.is_none() {
        app.pending_raw_open = Some(raw);
    } else {
        app.pending_raw_opens.push_back(raw);
    }
    Ok(())
}
fn next(app: &mut ImagenorApp) -> Option<RawOpen> {
    app.pending_raw_open.take().or_else(|| app.pending_raw_opens.pop_front())
}
fn sidecar(raw: &RawOpen) -> Option<String> {
    raw.path.as_ref().map(|p| std::path::Path::new(p).with_extension("xmp").to_string_lossy().into_owned())
}
fn curve(raw: &RawOpen) -> Option<Arc<Vec<[f32; 2]>>> {
    match (&raw.bytes, &raw.path) {
        (Some(b), _) => Some(Arc::new(imagenor_io::raw::tone_curve(b))),
        #[cfg(not(target_arch = "wasm32"))]
        (None, Some(p)) => imagenor_format::read_file_limited(std::path::Path::new(p), 512 << 20).ok().map(|b| Arc::new(imagenor_io::raw::tone_curve(&b))),
        _ => None,
    }
}
fn automatic(base: &[[f32; 4]], lab: &imagenor_cms::Transform) -> f32 {
    let input: Vec<f32> = base.iter().flat_map(|p| p.iter().copied()).collect();
    let mut values = vec![0.0f32; base.len() * 3];
    lab.convert_f32(&input, 4, &mut values, 3, false);
    let mut light: Vec<f32> = values
        .as_chunks::<3>()
        .0
        .iter()
        .zip(base)
        .filter(|(_, p)| p[3] > 0.0)
        .map(|(p, _)| {
            let l = p[0] * 100.0;
            if l > 8.0 { ((l + 16.0) / 116.0).powi(3) } else { l / 903.2963 }
        })
        .filter(|v| *v > 0.0 && v.is_finite())
        .collect();
    if light.is_empty() {
        return 0.0;
    }
    let mid = light.len() / 2;
    let (_, median, _) = light.select_nth_unstable_by(mid, f32::total_cmp);
    (0.18 / (*median).max(1e-6)).log2().clamp(-5.0, 5.0)
}
fn held(app: &ImagenorApp, raw: RawOpen) -> Result<(Held, Item), String> {
    let at = document_index(app, raw.document).ok_or("the RAW document was closed")?;
    let state = &app.session.documents()[at];
    if state.revision != raw.revision {
        return Err("the RAW document changed before Camera Raw opened; it was kept".into());
    }
    let doc = &state.doc;
    let surf = doc.layers.iter().find_map(|l| l.surface()).ok_or("the RAW document has no raster preview")?;
    let area = doc.bounds();
    let (w, h) = (area.width().max(1) as usize, area.height().max(1) as usize);
    let k = w.max(h).div_ceil(THUMB_SIDE).max(1);
    let (tw, th) = (w.div_ceil(k), h.div_ceil(k));
    let mut base = Vec::new();
    base.try_reserve_exact(tw * th).map_err(|e| e.to_string())?;
    for y in 0..th {
        for x in 0..tw {
            let (sx, sy) = (area.x0 + (x * k + k / 2).min(w - 1) as i32, area.y0 + (y * k + k / 2).min(h - 1) as i32);
            let mut px = [[0.0; 4]; 1];
            surf.read_rgba_into(Rect::new(sx, sy, sx.saturating_add(1), sy.saturating_add(1)), &mut px);
            base.push(px[0]);
        }
    }
    let gamma = imagenor_engine::lens_cmds::encoding_gamma(doc);
    let mut defaults = CameraRaw { encoding_gamma: gamma, ..Default::default() };
    if app.session.prefs().raw_defaults.apply_auto_tone {
        let source = imagenor_engine::color_cmds::composite_profile(doc);
        let lab = imagenor_cms::cached(&source, imagenor_cms::Builtin::LabD50.profile(), Default::default()).map_err(|e| e.to_string())?;
        defaults.exposure = automatic(&base, &lab);
    }
    #[cfg(target_arch = "wasm32")]
    let (initial, unsupported) = (defaults.clone(), Vec::new());
    #[cfg(not(target_arch = "wasm32"))]
    let (initial, unsupported) = {
        let mut initial = defaults.clone();
        let mut unsupported = Vec::new();
        if let Some(path) = sidecar(&raw) {
            match imagenor_format::read_file_limited(std::path::Path::new(&path), imagenor_io::camera_raw_xmp::MAX_XMP_BYTES as u64) {
                Ok(b) => {
                    let report = imagenor_io::camera_raw_xmp::load(&mut initial, &b).map_err(|e| format!("{path}: {e}"))?;
                    unsupported = report.ignored.into_iter().take(32).map(|s| s.chars().take(80).collect()).collect();
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{path}: {e}")),
            }
        }
        (initial, unsupported)
    };
    let opening = Settings { params: initial, demosaic: raw.demosaic };
    let defaults = Settings { params: defaults, demosaic: app.session.prefs().raw_defaults.demosaic.method() };
    let display = app.session.color.canvas_display(doc).map_err(|e| e.to_string())?;
    let c = curve(&raw);
    let float = doc.depth == imagenor_doc::SampleType::F32;
    Ok((
        Held {
            raw,
            revision: state.revision,
            base: Arc::new(base),
            size: (tw, th),
            full_w: w,
            display,
            curve: c,
            float,
            texture: None,
            rendered: None,
            thumb_revision: 0,
            unsupported,
            press_modifiers: None,
        },
        Item { opening: opening.clone(), defaults, current: opening },
    ))
}
pub(super) fn open_pending(app: &mut ImagenorApp, ctx: &egui::Context) -> Result<(), String> {
    if app.raw_open_batch.is_some() || app.raw_redevelop.is_some() {
        return Ok(());
    }
    if app.camera_raw.is_none() {
        let Some(raw) = next(app) else { return Ok(()) };
        let (first, item) = held(app, raw)?;
        let raw = first.raw.clone();
        open_raw(app, ctx, raw)?;
        if let Some(d) = app.camera_raw.as_mut() {
            d.filmstrip = Some(Filmstrip { held: vec![first], model: Workspace::new(vec![item])? });
            restore(d);
        }
    }
    if app.camera_raw.as_ref().is_none_or(|d| d.filmstrip.is_none()) {
        return Ok(());
    }
    while let Some(raw) = next(app) {
        let (held, item) = held(app, raw)?;
        let Some(f) = app.camera_raw.as_mut().and_then(|d| d.filmstrip.as_mut()) else { break };
        f.model.append(item)?;
        f.held.push(held);
    }
    if let Some(id) = app.camera_raw.as_ref().and_then(|d| d.raw_open.as_ref()).map(|r| r.document)
        && let Some(i) = document_index(app, id)
    {
        app.session.set_active(i);
    }
    Ok(())
}
fn restore(d: &mut CameraRawDialog) {
    let Some(f) = &d.filmstrip else { return };
    let at = f.model.shown();
    let item = &f.model.items()[at];
    if d.params.point_curve != item.current.params.point_curve
        || d.params.point_curve_red != item.current.params.point_curve_red
        || d.params.point_curve_green != item.current.params.point_curve_green
        || d.params.point_curve_blue != item.current.params.point_curve_blue
    {
        d.curve_state = Default::default();
    }
    d.params = item.current.params.clone();
    d.original = item.opening.params.clone();
    if let Some(raw) = &mut d.raw_open {
        raw.demosaic = item.current.demosaic;
    }
    d.dirty = true;
    d.edit_origin = None;
}
pub(super) fn publish(d: &mut CameraRawDialog) -> Result<bool, String> {
    let Some(f) = &mut d.filmstrip else { return Ok(false) };
    let demosaic = d.raw_open.as_ref().map_or(f.model.items()[f.model.shown()].current.demosaic, |r| r.demosaic);
    let result = f.model.edit_shown(Settings { params: d.params.clone(), demosaic });
    if result.is_err() {
        restore(d);
    }
    result
}
pub(super) fn history(d: &mut CameraRawDialog, redo: bool) -> bool {
    if publish(d).is_err() {
        return false;
    }
    let Some(f) = &mut d.filmstrip else { return false };
    let changed = if redo { f.model.redo() } else { f.model.undo() };
    if changed {
        restore(d);
    }
    changed
}
fn supported() -> Vec<Group> {
    Group::ALL.into_iter().filter(|g| !g.fields().is_empty()).collect()
}
fn requested(model: &Workspace, value: &Value) -> Result<Copied, String> {
    let (groups, modified) = match value {
        Value::Bool(true) => (supported(), false),
        Value::Array(_) => (serde_json::from_value(value.clone()).map_err(|e| format!("settings groups: {e}"))?, false),
        Value::Object(o) => {
            if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "groups" | "modified" | "fields")) {
                return Err(format!("unknown settings choice {k}"));
            }
            let groups = match o.get("groups") {
                Some(v) => serde_json::from_value(v.clone()).map_err(|e| format!("settings groups: {e}"))?,
                None => supported(),
            };
            let modified = match o.get("modified") {
                None => false,
                Some(Value::Bool(b)) => *b,
                _ => return Err("modified must be a boolean".into()),
            };
            (groups, modified)
        }
        _ => return Err("settings choices must be groups, true, or an options object".into()),
    };
    let mut copy = model.copy(&groups, modified)?;
    if let Some(fields) = value.get("fields") {
        let fields: Vec<String> = serde_json::from_value(fields.clone()).map_err(|e| format!("settings fields: {e}"))?;
        if fields.iter().any(|f| !copy.fields.contains(f)) {
            return Err("a requested settings field is unsupported or outside the chosen groups".into());
        }
        copy.fields = fields.into_iter().collect();
    }
    Ok(copy)
}
pub(super) struct Plan {
    model: Workspace,
    filmstrip: bool,
    clipboard: Option<Copied>,
    mutating: bool,
    current: Settings,
}
impl Plan {
    pub(super) fn current(&self) -> &Settings {
        &self.current
    }
    pub(super) fn original(&self) -> &Settings {
        &self.model.items()[self.model.shown()].opening
    }
    pub(super) fn is_filmstrip(&self) -> bool {
        self.filmstrip
    }
    pub(super) fn finish(&mut self, params: &CameraRaw, demosaic: Option<imagenor_io::raw::Demosaic>) -> Result<(), String> {
        self.current = Settings { params: params.clone(), demosaic: demosaic.unwrap_or(self.current.demosaic) };
        if self.mutating {
            self.model.edit_shown(self.current.clone())?;
        }
        Ok(())
    }
}
pub(super) fn prepare(d: &CameraRawDialog, ui_state: &crate::UiState, ui: &Value) -> Result<Plan, String> {
    let filmstrip = d.filmstrip.is_some();
    let mut model = match &d.filmstrip {
        Some(f) => f.model.clone(),
        None => {
            let now = Settings { params: d.params.clone(), demosaic: imagenor_io::raw::Demosaic::Ahd };
            let original = Settings { params: d.original.clone(), ..now.clone() };
            let defaults = Settings { params: CameraRaw { encoding_gamma: d.params.encoding_gamma, ..Default::default() }, ..now.clone() };
            Workspace::new(vec![Item { opening: original, defaults, current: now }])?
        }
    };
    let special =
        ["sync", "copy", "paste", "resetToOpen", "resetToDefault", "applyPrevious"].iter().any(|k| ui.get(*k).is_some_and(|v| v != &Value::Bool(false)));
    let selection = ui.get("set").is_some_and(|v| v.get("select").is_some() || v.get("show").is_some());
    let mutating = special
        || selection
        || ["set", "demosaic", "undo", "redo", "commit", "done", "saveImages"].iter().any(|k| ui.get(*k).is_some_and(|v| v != &Value::Bool(false)));
    if filmstrip && mutating {
        model.edit_shown(Settings {
            params: d.params.clone(),
            demosaic: d.raw_open.as_ref().map_or(model.items()[model.shown()].current.demosaic, |r| r.demosaic),
        })?;
    }
    if let Some(set) = ui.get("set") {
        if let Some(show) = set.get("show") {
            if !filmstrip {
                return Err("show applies only to a RAW filmstrip".into());
            }
            let at = show.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("show must be an image index")?;
            model.click(at, false, false)?;
        }
        if let Some(select) = set.get("select") {
            if !filmstrip {
                return Err("select applies only to a RAW filmstrip".into());
            }
            let at: Vec<usize> = serde_json::from_value(select.clone()).map_err(|e| format!("select: {e}"))?;
            model.select(&at)?;
        }
    }
    let mut clipboard = None;
    if let Some(v) = ui.get("sync") {
        let copy = requested(&model, v)?;
        model.paste(&copy)?;
    }
    if let Some(v) = ui.get("copy") {
        clipboard = Some(requested(&model, v)?);
    }
    if ui.get("paste") == Some(&Value::Bool(true)) {
        model.paste(ui_state.camera_raw_copied.as_ref().ok_or("no Camera Raw settings have been copied")?)?;
    }
    if ui.get("resetToOpen") == Some(&Value::Bool(true)) {
        model.reset(true)?;
    }
    if ui.get("resetToDefault") == Some(&Value::Bool(true)) {
        model.reset(false)?;
    }
    if ui.get("applyPrevious") == Some(&Value::Bool(true)) {
        model.previous(ui_state.camera_raw_previous.as_ref().ok_or("no successfully opened RAW settings are available")?)?;
    }
    let current = if special || selection {
        model.items()[model.shown()].current.clone()
    } else {
        Settings { params: d.params.clone(), demosaic: d.raw_open.as_ref().map_or(imagenor_io::raw::Demosaic::Ahd, |r| r.demosaic) }
    };
    Ok(Plan { model, filmstrip, clipboard, mutating, current })
}
pub(super) fn install(app: &mut ImagenorApp, ctx: &egui::Context, plan: Plan) -> Result<(), String> {
    let mut d = app.camera_raw.take().ok_or("Camera Raw is closed")?;
    if plan.filmstrip {
        let Some(mut f) = d.filmstrip.take() else {
            app.camera_raw = Some(d);
            return Err("RAW filmstrip is missing".into());
        };
        let old = std::mem::replace(&mut f.model, plan.model);
        let at = f.model.shown();
        if old.shown() != at {
            let raw = f.held.get(at).map(|h| h.raw.clone()).ok_or("the selected RAW source is missing")?;
            let active = app.session.active().map(|s| s.doc.id);
            let scope = app.ui.camera_raw_scope.clone();
            let navigation = app.ui.camera_raw_preview;
            if let Err(e) = open_raw(app, ctx, raw) {
                f.model = old;
                d.filmstrip = Some(f);
                app.camera_raw = Some(d);
                app.ui.camera_raw_scope = scope;
                app.ui.camera_raw_preview = navigation;
                if let Some(i) = active.and_then(|id| document_index(app, id)) {
                    app.session.set_active(i);
                }
                return Err(e);
            }
            if let Some(next) = app.camera_raw.as_mut() {
                next.filmstrip = Some(f);
                restore(next);
            }
        } else {
            if plan.mutating {
                let current = &f.model.items()[f.model.shown()].current;
                if let Some(raw) = d.raw_open.as_mut() {
                    raw.demosaic = current.demosaic;
                }
            }
            d.filmstrip = Some(f);
            app.camera_raw = Some(d);
        }
    } else {
        app.camera_raw = Some(d);
    }
    if let Some(copy) = plan.clipboard {
        app.ui.camera_raw_copied = Some(copy);
    }
    Ok(())
}

#[derive(Clone)]
struct Opening {
    raw: RawOpen,
    params: CameraRaw,
    remember: bool,
}
pub(crate) struct OpenPlan {
    queue: std::collections::VecDeque<Opening>,
    inflight: Option<Opening>,
    files: Vec<Value>,
    errors: Vec<Value>,
    stopped: bool,
}
fn unchanged(app: &ImagenorApp, raw: &RawOpen, revision: u64) -> bool {
    document_index(app, raw.document).is_some_and(|i| app.session.documents()[i].revision == revision)
}
fn close_owned(app: &mut ImagenorApp, raw: &RawOpen, revision: u64) {
    if unchanged(app, raw, revision)
        && let Some(i) = document_index(app, raw.document)
    {
        app.session.close(i);
    }
}
pub(super) fn status(app: &ImagenorApp) -> Value {
    match &app.raw_open_batch {
        Some(p) => json!({"pending":true,"remaining":p.queue.len()+usize::from(p.inflight.is_some()),"files":p.files,"errors":p.errors}),
        None => json!({"pending":false,"last":app.ui.camera_raw_last_open}),
    }
}
pub(super) fn open_selected(app: &mut ImagenorApp) -> Result<Value, String> {
    if app.raw_save_images.is_some() {
        return Err("Stop Saving or wait for it to finish before opening images".into());
    }
    {
        let d = app.camera_raw.as_mut().ok_or("Camera Raw is closed")?;
        publish(d)?;
    }
    let f = app.camera_raw.as_ref().and_then(|d| d.filmstrip.as_ref()).ok_or("no RAW filmstrip")?;
    let selected = f.model.selected();
    for at in &selected {
        let h = &f.held[*at];
        if !unchanged(app, &h.raw, h.revision) {
            return Err(format!("{} changed while Camera Raw was open; the document was kept", h.raw.name));
        }
    }
    let mut d = app.camera_raw.take().ok_or("Camera Raw is closed")?;
    let f = d.filmstrip.take().ok_or("no RAW filmstrip")?;
    let mut order = selected.clone();
    if let Some(at) = order.iter().position(|i| *i == f.model.shown()) {
        order.swap(0, at);
    }
    let queue = order
        .into_iter()
        .map(|at| {
            let mut raw = f.held[at].raw.clone();
            raw.demosaic = f.model.items()[at].current.demosaic;
            Opening { raw, params: f.model.items()[at].current.params.clone(), remember: at == f.model.shown() }
        })
        .collect();
    for (at, h) in f.held.iter().enumerate() {
        if !selected.contains(&at) {
            close_owned(app, &h.raw, h.revision);
        }
    }
    app.raw_open_batch = Some(OpenPlan { queue, inflight: None, files: Vec::new(), errors: Vec::new(), stopped: false });
    advance(app)
}
fn report_finished(app: &mut ImagenorApp, plan: OpenPlan) -> Value {
    let mut report = json!({"files":plan.files,"errors":plan.errors,"stopped":plan.stopped,"pending":false});
    // Existing single-image control callers keep the native Open reply fields. Batch
    // status is additive; failures never masquerade as a successful single-image open.
    if plan.files.len() == 1
        && plan.errors.is_empty()
        && !plan.stopped
        && let Some(result) = plan.files.first().and_then(|f| f.get("result")).and_then(Value::as_object)
        && let Some(out) = report.as_object_mut()
    {
        for (key, value) in result {
            out.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    app.ui.camera_raw_last_open = Some(report.clone());
    app.ui.status =
        format!("Opened {} RAW image(s){}", plan.files.len(), if plan.errors.is_empty() { String::new() } else { format!("; {} failed", plan.errors.len()) });
    app.ui.status_error = !plan.stopped && !plan.errors.is_empty();
    if plan.stopped {
        app.ui.status = format!("Stopped opening RAW images ({} opened)", plan.files.len());
    }
    app.sync_views();
    report
}
fn advance(app: &mut ImagenorApp) -> Result<Value, String> {
    loop {
        let Some(mut plan) = app.raw_open_batch.take() else { return Ok(status(app)) };
        let Some(work) = plan.queue.pop_front().filter(|_| !plan.stopped) else { return Ok(report_finished(app, plan)) };
        if !unchanged(app, &work.raw, work.raw.revision) {
            plan.errors.push(json!({"name":work.raw.name,"error":"the RAW document changed while waiting; it was kept"}));
            app.raw_open_batch = Some(plan);
            continue;
        }
        plan.inflight = Some(work.clone());
        app.raw_open_batch = Some(plan);
        match commit_open_raw(app, &work.params, &work.raw) {
            Ok(mut reply) if app.raw_redevelop.is_some() => {
                if let Some(o) = reply.as_object_mut() {
                    o.insert("rawBatch".into(), true.into());
                }
                return Ok(reply);
            }
            Ok(reply) => {
                let Some(mut plan) = app.raw_open_batch.take() else { return Err("RAW opening state is missing".into()) };
                plan.inflight = None;
                plan.files.push(json!({"name":work.raw.name,"sourceDocument":work.raw.document.0,"result":reply}));
                if work.remember {
                    app.ui.camera_raw_previous = Some(work.params);
                }
                app.raw_open_batch = Some(plan);
            }
            Err(e) => {
                let Some(mut plan) = app.raw_open_batch.take() else { return Err(e) };
                plan.inflight = None;
                plan.errors.push(json!({"name":work.raw.name,"error":e}));
                app.raw_open_batch = Some(plan);
            }
        }
    }
}
pub(super) fn redevelop_finished(app: &mut ImagenorApp, success: bool, cancelled: bool) {
    let Some(mut plan) = app.raw_open_batch.take() else { return };
    let Some(work) = plan.inflight.take() else {
        app.raw_open_batch = Some(plan);
        return;
    };
    if success {
        plan.files.push(json!({"name":work.raw.name,"sourceDocument":work.raw.document.0}));
        if work.remember {
            app.ui.camera_raw_previous = Some(work.params);
        }
    } else {
        plan.errors.push(json!({"name":work.raw.name,"error":if cancelled{"cancelled".into()}else{app.ui.status.clone()}}));
    }
    plan.stopped |= cancelled;
    app.raw_open_batch = Some(plan);
    if let Err(e) = advance(app) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}
pub(super) fn cancel(app: &mut ImagenorApp) {
    let Some(mut d) = app.camera_raw.take() else { return };
    if let Some(f) = d.filmstrip.take() {
        for h in f.held {
            close_owned(app, &h.raw, h.revision);
        }
    }
    while let Some(raw) = next(app) {
        let revision = raw.revision;
        close_owned(app, &raw, revision);
    }
    app.sync_views();
    app.ui.status = "Cancelled opening RAW images".into();
    app.ui.status_error = false;
}
pub(super) fn done(app: &mut ImagenorApp) -> Result<Value, String> {
    if app.raw_save_images.is_some() {
        return Err("Stop Saving or wait for it to finish before Done".into());
    }
    let d = app.camera_raw.as_mut().ok_or("Camera Raw is closed")?;
    publish(d)?;
    let f = d.filmstrip.as_ref().ok_or("Done applies only to RAW files")?;
    let writes: Vec<_> = f.held.iter().zip(f.model.items()).map(|(h, i)| (h.raw.clone(), h.revision, i.current.params.clone())).collect();
    let shown = f.model.shown();
    let mut files = Vec::new();
    let mut errors = Vec::new();
    for (raw, revision, params) in &writes {
        let attempt = (|| -> Result<String, String> {
            if !unchanged(app, raw, *revision) {
                return Err("the RAW document changed while the dialog was open; it was kept".into());
            }
            let path = sidecar(raw).ok_or("Done saves settings beside the original RAW file; this image has no file path")?;
            if let Some(gate) = app.session.authorize {
                gate("file.saveACopy", &json!({"path":path})).map_err(|e| e.to_string())?;
            }
            #[cfg(not(target_arch = "wasm32"))]
            let existing = match imagenor_format::read_file_limited(std::path::Path::new(&path), imagenor_io::camera_raw_xmp::MAX_XMP_BYTES as u64) {
                Ok(b) => b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                Err(e) => return Err(e.to_string()),
            };
            #[cfg(target_arch = "wasm32")]
            let existing = Vec::new();
            let merged = imagenor_io::camera_raw_xmp::merge_settings(params, &existing)?;
            let writer = app.services.write.as_mut().ok_or("no sidecar writer is configured")?;
            writer(&path, merged.as_bytes())?;
            Ok(path)
        })();
        match attempt {
            Ok(path) => files.push(path),
            Err(e) => errors.push(json!({"file":raw.name,"error":e})),
        }
    }
    let report = json!({"kind":"settings","files":files,"errors":errors});
    app.ui.camera_raw_save_result = Some(report.clone());
    if errors.is_empty() {
        if let Some((_, _, settings)) = writes.get(shown) {
            app.ui.camera_raw_previous = Some(settings.clone());
        }
        app.camera_raw = None;
        for (raw, revision, _) in writes {
            close_owned(app, &raw, revision);
        }
        app.sync_views();
        app.ui.status = "Saved RAW settings".into();
        app.ui.status_error = false;
    } else {
        app.ui.status = format!("Could not save settings for {} RAW image(s)", errors.len());
        app.ui.status_error = true;
    }
    Ok(report)
}

#[derive(Clone, Copy)]
pub(super) struct StripClick {
    index: usize,
    shift: bool,
    command: bool,
}
pub(super) fn width(d: &CameraRawDialog) -> f32 {
    if d.filmstrip.is_some() { THUMB_SIDE as f32 + 16.0 } else { 0.0 }
}
pub(super) fn selected_count(d: &CameraRawDialog) -> usize {
    d.filmstrip.as_ref().map_or(1, |f| f.model.selected().len())
}
pub(super) fn done_available(d: &CameraRawDialog) -> bool {
    d.filmstrip.as_ref().is_some_and(|f| f.held.iter().all(|h| h.raw.path.is_some()))
}
pub(super) fn title_suffix(d: &CameraRawDialog) -> String {
    d.filmstrip.as_ref().map_or(String::new(), |f| format!(" — {}/{} selected", f.model.selected().len(), f.held.len()))
}
fn refresh_thumb(held: &mut Held, params: &CameraRaw, ctx: &egui::Context) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let Ok(_guard) = PROXY_WORKER.try_lock() else { return false };
    let frame = ProxyJob {
        proxy: held.base.clone(),
        selection: None,
        raw_curve: held.curve.clone(),
        params: params.clone(),
        float: held.float,
        size: held.size,
        full_w: held.full_w,
        display: held.display.clone(),
    }
    .run_until(&|| false);
    let Some(frame) = frame else { return false };
    if let Some(texture) = held.texture.as_mut() {
        texture.set(frame.image, egui::TextureOptions::LINEAR);
    } else {
        held.texture = Some(ctx.load_texture(format!("raw-thumb-{}", held.raw.document.0), frame.image, egui::TextureOptions::LINEAR));
    }
    held.rendered = Some(params.clone());
    held.thumb_revision = held.thumb_revision.saturating_add(1);
    true
}
pub(super) fn paint_strip(
    d: &mut CameraRawDialog,
    ui: &mut egui::Ui,
    rect: ERect,
    can_paste: bool,
    can_previous: bool,
) -> (Option<StripClick>, Option<&'static str>) {
    let Some(f) = d.filmstrip.as_mut() else { return (None, None) };
    let t = Tokens::get(ui.ctx());
    let mut click = None;
    let mut action = None;
    let mut budget = 2usize;
    let mut strip = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 6.0))));
    strip.label(format!("{}/{} selected", f.model.selected().len(), f.held.len()));
    egui::ScrollArea::vertical().id_salt("raw-filmstrip").max_height((rect.height() - 70.0).max(80.0)).show(&mut strip, |ui| {
        for (at, h) in f.held.iter_mut().enumerate() {
            let params = &f.model.items()[at].current.params;
            let selected = f.model.selected().contains(&at);
            let (r, response) = ui.allocate_exact_size(vec2(THUMB_SIDE as f32, THUMB_SIDE as f32 * 0.75 + 24.0), Sense::click());
            response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &h.raw.name));
            if r.intersects(ui.clip_rect()) {
                if h.rendered.as_ref() != Some(params) {
                    if budget > 0 && refresh_thumb(h, params, ui.ctx()) {
                        budget -= 1;
                    } else {
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
                    }
                }
                let painter = ui.painter().with_clip_rect(r);
                painter.rect_filled(r, 3.0, if selected { t.accent.linear_multiply(0.18) } else { t.dock });
                let image = ERect::from_min_max(r.min + vec2(4.0, 4.0), pos2(r.right() - 4.0, r.bottom() - 24.0));
                if let Some(tex) = &h.texture {
                    let scale = (image.width() / h.size.0 as f32).min(image.height() / h.size.1 as f32);
                    let image = ERect::from_center_size(image.center(), vec2(h.size.0 as f32, h.size.1 as f32) * scale);
                    painter.image(tex.id(), image, ERect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
                }
                painter.text(
                    pos2(r.left() + 4.0, r.bottom() - 12.0),
                    Align2::LEFT_CENTER,
                    format!("{}{}", if h.unsupported.is_empty() { "" } else { "! " }, h.raw.name),
                    FontId::proportional(11.0),
                    t.text,
                );
                painter.rect_stroke(
                    r,
                    3.0,
                    Stroke::new(if at == f.model.shown() { 2.0 } else { 1.0 }, if selected { t.accent } else { t.separator }),
                    egui::StrokeKind::Inside,
                );
            }
            if response.is_pointer_button_down_on() && h.press_modifiers.is_none() {
                h.press_modifiers = Some(ui.input(|i| i.modifiers));
            }
            if response.clicked() {
                let m = h.press_modifiers.take().unwrap_or_else(|| ui.input(|i| i.modifiers));
                click = Some(StripClick { index: at, shift: m.shift, command: m.command });
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                h.press_modifiers = None;
            }
            if !h.unsupported.is_empty() {
                response.clone().on_hover_text(format!("Sidecar settings not supported: {}", h.unsupported.join(", ")));
            }
            response.context_menu(|ui| {
                action = settings_rows(ui, true, f.model.selected().len() > 1, can_paste, can_previous).or(action);
            });
            ui.add_space(4.0);
        }
    });
    if strip.add_enabled(f.model.selected().len() > 1, egui::Button::new("Synchronize…")).clicked() {
        action = Some("sync");
    }
    (click, action)
}
pub(super) fn click(app: &mut ImagenorApp, ctx: &egui::Context, click: StripClick) -> Result<(), String> {
    {
        let d = app.camera_raw.as_mut().ok_or("Camera Raw is closed")?;
        publish(d)?;
    }
    let d = app.camera_raw.as_ref().ok_or("Camera Raw is closed")?;
    let mut plan = prepare(d, &app.ui, &json!({}))?;
    let focused = plan.model.click(click.index, click.shift, click.command)?;
    plan.current = plan.model.items()[plan.model.shown()].current.clone();
    let shown = plan.current.clone();
    install(app, ctx, plan)?;
    if let Some(d) = app.camera_raw.as_mut() {
        d.params = shown.params;
        if let Some(raw) = &mut d.raw_open {
            raw.demosaic = shown.demosaic;
        }
        d.dirty |= focused;
    }
    Ok(())
}
pub(super) fn keys(d: &mut CameraRawDialog, ctx: &egui::Context) -> Option<&'static str> {
    if d.filmstrip.is_some()
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A))
        && publish(d).is_ok()
        && let Some(f) = d.filmstrip.as_mut()
    {
        f.model.select_all();
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::C)) {
        return Some("copy");
    }
    if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::V)) {
        return Some("paste");
    }
    None
}
fn settings_rows(ui: &mut egui::Ui, raw: bool, multi: bool, can_paste: bool, can_previous: bool) -> Option<&'static str> {
    let mut action = None;
    for (text, id, enabled) in [
        ("Synchronize…", "sync", raw && multi),
        ("Copy Edit Settings…", "copy", true),
        ("Paste Edit Settings", "paste", can_paste),
        ("Reset to Open Settings", "reset_open", true),
        ("Reset to Default Settings", "reset_default", true),
        ("Apply Previous Settings", "previous", can_previous),
    ] {
        if ui.add_enabled(enabled, egui::Button::new(text)).clicked() {
            action = Some(id);
            ui.close();
        }
    }
    action
}
pub(super) fn settings_menu(ui: &mut egui::Ui, d: &CameraRawDialog, can_paste: bool, can_previous: bool) -> Option<&'static str> {
    let mut action = None;
    ui.menu_button("More settings", |ui| {
        action = settings_rows(ui, d.filmstrip.is_some(), selected_count(d) > 1, can_paste, can_previous);
    });
    action
}
#[derive(Clone, Copy)]
enum Purpose {
    Sync,
    Copy,
}
pub(super) struct Picker {
    purpose: Purpose,
    fields: BTreeSet<String>,
    subset: u8,
}
pub(super) fn subdialog_open(app: &ImagenorApp) -> bool {
    app.camera_raw.as_ref().is_some_and(|d| d.settings_picker.is_some() || d.save_prompt.is_some())
}
pub(super) fn action(app: &mut ImagenorApp, ctx: &egui::Context, action: &str) -> Result<(), String> {
    if matches!(action, "sync" | "copy") {
        let d = app.camera_raw.as_mut().ok_or("Camera Raw is closed")?;
        publish(d)?;
        d.settings_picker = Some(Picker {
            purpose: if action == "sync" { Purpose::Sync } else { Purpose::Copy },
            fields: supported().iter().flat_map(|g| g.fields().iter().map(|f| (*f).to_owned())).collect(),
            subset: 0,
        });
        return Ok(());
    }
    if action == "save_images" {
        return super::save_images::park(app);
    }
    let ui = match action {
        "paste" => json!({"paste":true}),
        "reset_open" => json!({"resetToOpen":true}),
        "reset_default" => json!({"resetToDefault":true}),
        "previous" => json!({"applyPrevious":true}),
        "done" => {
            done(app)?;
            return Ok(());
        }
        _ => return Ok(()),
    };
    super::menu_update(app, ctx, &ui).ok_or("Camera Raw is closed")??;
    Ok(())
}
pub(super) fn show_picker(app: &mut ImagenorApp, ctx: &egui::Context) {
    let Some(d) = app.camera_raw.as_mut() else { return };
    let Some(mut picker) = d.settings_picker.take() else { return };
    let title = match picker.purpose {
        Purpose::Sync => "Synchronize Settings",
        Purpose::Copy => "Copy Edit Settings",
    };
    let mut ok = false;
    let mut cancel = false;
    let modal = egui::Modal::new(egui::Id::new("raw-settings-picker")).show(ctx, |ui| {
        ui.set_width(390.0);
        ui.heading(title);
        let old = picker.subset;
        widgets::dropdown(ui, "raw-settings-subset", &mut picker.subset, &[(0, "All"), (1, "Modified"), (2, "None"), (3, "Custom")], 180.0);
        if old != picker.subset {
            picker.fields = match picker.subset {
                0 => supported().iter().flat_map(|g| g.fields().iter().map(|s| (*s).to_owned())).collect(),
                1 => {
                    let p = prepare(d, &app.ui, &json!({}));
                    p.and_then(|p| p.model.copy(&supported(), true)).map(|c| c.fields).unwrap_or_default()
                }
                3 => picker.fields.clone(),
                _ => BTreeSet::new(),
            };
        }
        egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 180.0).max(160.0)).show(ui, |ui| {
            for group in Group::ALL {
                let fields = group.fields();
                let enabled = !fields.is_empty();
                let mut checked = enabled && fields.iter().all(|f| picker.fields.contains(*f));
                ui.horizontal(|ui| {
                    if ui.add_enabled(enabled, egui::Checkbox::new(&mut checked, group.label())).changed() {
                        picker.subset = 3;
                        for field in fields {
                            if checked {
                                picker.fields.insert((*field).to_owned());
                            } else {
                                picker.fields.remove(*field);
                            }
                        }
                    }
                    if group == Group::Light {
                        ui.menu_button("Individual controls", |ui| {
                            for field in fields {
                                let mut selected = picker.fields.contains(*field);
                                if ui
                                    .checkbox(
                                        &mut selected,
                                        match *field {
                                            "exposure" => "Exposure",
                                            "contrast" => "Contrast",
                                            "highlights" => "Highlights",
                                            "shadows" => "Shadows",
                                            "whites" => "Whites",
                                            "blacks" => "Blacks",
                                            _ => "Light",
                                        },
                                    )
                                    .changed()
                                {
                                    picker.subset = 3;
                                    if selected {
                                        picker.fields.insert((*field).into());
                                    } else {
                                        picker.fields.remove(*field);
                                    }
                                }
                            }
                        });
                    }
                });
            }
        });
        if let Some(role) = widgets::dialog_buttons(
            ui,
            &[
                widgets::DialogButton::new(widgets::ButtonRole::Default, "OK", 84.0).enabled(!picker.fields.is_empty()),
                widgets::DialogButton::new(widgets::ButtonRole::Cancel, "Cancel", 84.0),
            ],
        ) {
            ok = role == widgets::ButtonRole::Default;
            cancel = role == widgets::ButtonRole::Cancel;
        }
    });
    cancel |= modal.should_close();
    if ok {
        let request = match picker.purpose {
            Purpose::Sync => json!({"sync":{"fields":picker.fields}}),
            Purpose::Copy => json!({"copy":{"fields":picker.fields}}),
        };
        if let Some(Err(e)) = super::menu_update(app, ctx, &request) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    } else if !cancel && let Some(d) = app.camera_raw.as_mut() {
        d.settings_picker = Some(picker);
    }
}
impl Filmstrip {
    pub(super) fn save_inputs(&self) -> Vec<imagenor_engine::file_cmds::RawSaveInput> {
        self.model
            .selected()
            .into_iter()
            .map(|at| {
                let h = &self.held[at];
                let settings = &self.model.items()[at].current;
                let input = imagenor_engine::file_cmds::RawSaveInput::new(h.raw.name.clone(), h.raw.path.clone(), settings.params.clone(), settings.demosaic);
                match &h.raw.bytes {
                    Some(bytes) => input.bytes(bytes.clone()),
                    None => input,
                }
            })
            .collect()
    }
}

pub(super) fn sidecar_note(ui: &mut egui::Ui, d: &CameraRawDialog) {
    if let Some(h) = d.filmstrip.as_ref().and_then(|f| f.held.get(f.model.shown()))
        && !h.unsupported.is_empty()
    {
        ui.weak("Some sidecar settings are not supported").on_hover_text(h.unsupported.join(", "));
    }
}
