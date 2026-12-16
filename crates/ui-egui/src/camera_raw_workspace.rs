//! Native multi-image RAW settings and bounded shared history. Adapted from PhotoCraft #22207
//! and the selection/synchronization model reviewed in craft-libs #7085 and #7099.
use imagenor_algo::camera_raw::CameraRaw;
use imagenor_io::raw::Demosaic;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(crate) const MAX_ITEMS: usize = 128;
const MAX_STATE: usize = 8 << 20;
const MAX_HISTORY: usize = 16 << 20;
const HISTORY_STEPS: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Group {
    WhiteBalance,
    Light,
    Color,
    ToneCurve,
    ColorMixer,
    ColorGrading,
    Effects,
    Vignette,
    Grain,
    Detail,
    Calibration,
    Profile,
    Treatment,
    Optics,
    Geometry,
    Crop,
    Masks,
    Spots,
    RedEye,
    LensBlur,
}
impl Group {
    pub(crate) const ALL: [Self; 20] = [
        Self::WhiteBalance,
        Self::Light,
        Self::Color,
        Self::ToneCurve,
        Self::ColorMixer,
        Self::ColorGrading,
        Self::Effects,
        Self::Vignette,
        Self::Grain,
        Self::Detail,
        Self::Calibration,
        Self::Profile,
        Self::Treatment,
        Self::Optics,
        Self::Geometry,
        Self::Crop,
        Self::Masks,
        Self::Spots,
        Self::RedEye,
        Self::LensBlur,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::WhiteBalance => "White Balance",
            Self::Light => "Light",
            Self::Color => "Color",
            Self::ToneCurve => "Tone Curve",
            Self::ColorMixer => "Color Mixer",
            Self::ColorGrading => "Color Grading",
            Self::Effects => "Effects",
            Self::Vignette => "Vignette",
            Self::Grain => "Grain",
            Self::Detail => "Detail",
            Self::Calibration => "Calibration",
            Self::Profile => "Profile",
            Self::Treatment => "Treatment",
            Self::Optics => "Optics",
            Self::Geometry => "Geometry",
            Self::Crop => "Crop",
            Self::Masks => "Masks",
            Self::Spots => "Spots",
            Self::RedEye => "Red Eye",
            Self::LensBlur => "Lens Blur",
        }
    }
    pub(crate) fn fields(self) -> &'static [&'static str] {
        match self {
            Self::WhiteBalance => &["temperature", "tint"],
            Self::Light => &["exposure", "contrast", "highlights", "shadows", "whites", "blacks"],
            Self::Color => &["vibrance", "saturation"],
            Self::ToneCurve => &[
                "curveHighlights",
                "curveLights",
                "curveDarks",
                "curveShadows",
                "curveSplits",
                "pointCurve",
                "pointCurveRed",
                "pointCurveGreen",
                "pointCurveBlue",
            ],
            Self::ColorMixer => &["hslHue", "hslSat", "hslLum"],
            Self::ColorGrading => &["gradeShadows", "gradeMidtones", "gradeHighlights", "gradeGlobal", "gradeBlending", "gradeBalance"],
            Self::Effects => &["texture", "clarity", "dehaze"],
            Self::Vignette => &["vignetteAmount", "vignetteMidpoint", "vignetteRoundness", "vignetteFeather", "vignetteHighlights", "vignetteStyle"],
            Self::Grain => &["grainAmount", "grainSize", "grainRoughness", "seed"],
            Self::Detail => &[
                "sharpenAmount",
                "sharpenRadius",
                "sharpenDetail",
                "sharpenMasking",
                "noiseLuminance",
                "noiseLuminanceDetail",
                "noiseColor",
                "noiseColorDetail",
            ],
            Self::Calibration
            | Self::Profile
            | Self::Treatment
            | Self::Optics
            | Self::Geometry
            | Self::Crop
            | Self::Masks
            | Self::Spots
            | Self::RedEye
            | Self::LensBlur => &[],
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    pub params: CameraRaw,
    pub demosaic: Demosaic,
}
impl Settings {
    fn bytes(&self) -> usize {
        std::mem::size_of::<Self>().saturating_add(self.params.vignette_style.len()).saturating_add(
            [&self.params.point_curve, &self.params.point_curve_red, &self.params.point_curve_green, &self.params.point_curve_blue]
                .iter()
                .fold(0usize, |n, v| n.saturating_add(v.len().saturating_mul(8))),
        )
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub opening: Settings,
    pub defaults: Settings,
    pub current: Settings,
}
#[derive(Clone, Debug)]
struct Snapshot {
    items: Vec<Settings>,
    bytes: usize,
}
#[derive(Clone, Debug)]
pub(crate) struct Workspace {
    items: Vec<Item>,
    shown: usize,
    selected: BTreeSet<usize>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    history_bytes: usize,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Copied {
    pub source: CameraRaw,
    pub fields: BTreeSet<String>,
}
impl Workspace {
    pub(crate) fn new(items: Vec<Item>) -> Result<Self, String> {
        if items.is_empty() || items.len() > MAX_ITEMS {
            return Err(format!("RAW filmstrip needs 1 to {MAX_ITEMS} images"));
        }
        if items.iter().fold(0usize, |n, i| n.saturating_add(i.current.bytes()).saturating_add(i.opening.bytes()).saturating_add(i.defaults.bytes()))
            > MAX_STATE
        {
            return Err("RAW settings exceed the workspace memory allowance".into());
        }
        Ok(Self { items, shown: 0, selected: BTreeSet::from([0]), undo: Vec::new(), redo: Vec::new(), history_bytes: 0 })
    }
    pub(crate) fn items(&self) -> &[Item] {
        &self.items
    }
    pub(crate) fn shown(&self) -> usize {
        self.shown
    }
    pub(crate) fn append(&mut self, item: Item) -> Result<(), String> {
        let state =
            self.items.iter().fold(0usize, |n, i| n.saturating_add(i.current.bytes()).saturating_add(i.opening.bytes()).saturating_add(i.defaults.bytes()));
        let cost = item.current.bytes().saturating_add(item.opening.bytes()).saturating_add(item.defaults.bytes());
        if self.items.len() >= MAX_ITEMS || state.saturating_add(cost) > MAX_STATE {
            return Err("RAW filmstrip exceeds its image or settings allowance".into());
        }
        self.history_bytes = self.history_bytes.saturating_sub(self.redo.iter().map(|s| s.bytes).sum::<usize>());
        self.redo.clear();
        while !self.undo.is_empty() && self.history_bytes.saturating_add(item.current.bytes().saturating_mul(self.undo.len())) > MAX_HISTORY {
            let old = self.undo.remove(0);
            self.history_bytes = self.history_bytes.saturating_sub(old.bytes);
        }
        for history in &mut self.undo {
            history.items.push(item.current.clone());
            history.bytes = history.bytes.saturating_add(item.current.bytes());
            self.history_bytes = self.history_bytes.saturating_add(item.current.bytes());
        }
        self.items.push(item);
        Ok(())
    }
    pub(crate) fn selected(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }
    pub(crate) fn select(&mut self, indices: &[usize]) -> Result<(), String> {
        if indices.iter().any(|i| *i >= self.items.len()) {
            return Err("no RAW image at that filmstrip position".into());
        }
        self.selected = indices.iter().copied().chain([self.shown]).collect();
        Ok(())
    }
    /// A modified click changes the selection beside the shown raw; a plain click shows one.
    pub(crate) fn click(&mut self, index: usize, shift: bool, command: bool) -> Result<bool, String> {
        if index >= self.items.len() {
            return Err("no RAW image at that filmstrip position".into());
        }
        if shift {
            self.selected = (self.shown.min(index)..=self.shown.max(index)).collect();
            return Ok(false);
        }
        if command {
            if index != self.shown && !self.selected.insert(index) {
                self.selected.remove(&index);
            }
            return Ok(false);
        }
        self.shown = index;
        self.selected = BTreeSet::from([index]);
        Ok(true)
    }
    pub(crate) fn select_all(&mut self) {
        self.selected = (0..self.items.len()).collect();
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            items: self.items.iter().map(|i| i.current.clone()).collect(),
            bytes: self.items.iter().fold(0usize, |n, i| n.saturating_add(i.current.bytes())),
        }
    }
    fn trim_history(&mut self, additional: usize) {
        while self.undo.len() + self.redo.len() >= HISTORY_STEPS || self.history_bytes.saturating_add(additional) > MAX_HISTORY {
            let old = if !self.undo.is_empty() {
                Some(self.undo.remove(0))
            } else if !self.redo.is_empty() {
                Some(self.redo.remove(0))
            } else {
                None
            };
            let Some(old) = old else { break };
            self.history_bytes = self.history_bytes.saturating_sub(old.bytes);
        }
    }
    fn apply(&mut self, planned: Vec<Settings>) -> Result<bool, String> {
        if planned.len() != self.items.len() {
            return Err("RAW edit does not match the filmstrip".into());
        }
        let bytes = planned.iter().fold(0usize, |n, i| n.saturating_add(i.bytes()));
        if bytes > MAX_STATE {
            return Err("RAW settings exceed the workspace memory allowance".into());
        }
        for (new, item) in planned.iter().zip(&self.items) {
            new.params.validate_changes(&item.opening.params)?;
        }
        if planned.iter().zip(&self.items).all(|(a, b)| a == &b.current) {
            return Ok(false);
        }
        let before = self.snapshot();
        self.history_bytes = self.history_bytes.saturating_sub(self.redo.iter().map(|s| s.bytes).sum::<usize>());
        self.redo.clear();
        self.trim_history(before.bytes);
        self.history_bytes = self.history_bytes.saturating_add(before.bytes);
        self.undo.push(before);
        for (item, next) in self.items.iter_mut().zip(planned) {
            item.current = next;
        }
        Ok(true)
    }
    pub(crate) fn edit_shown(&mut self, next: Settings) -> Result<bool, String> {
        let old = &self.items[self.shown].current;
        let a = serde_json::to_value(&old.params).map_err(|e| e.to_string())?;
        let b = serde_json::to_value(&next.params).map_err(|e| e.to_string())?;
        let fields: BTreeSet<String> =
            b.as_object().ok_or("RAW settings must be an object")?.iter().filter(|(k, v)| a.get(*k) != Some(*v)).map(|(k, _)| k.clone()).collect();
        let mut planned: Vec<_> = self.items.iter().map(|i| i.current.clone()).collect();
        for at in self.selected() {
            planned[at].params = copy_fields(&next.params, &planned[at].params, &fields)?;
            if old.demosaic != next.demosaic {
                planned[at].demosaic = next.demosaic;
            }
            if planned.iter().fold(0usize, |n, i| n.saturating_add(i.bytes())) > MAX_STATE {
                return Err("RAW settings exceed the workspace memory allowance".into());
            }
        }
        self.apply(planned)
    }
    pub(crate) fn copy(&self, groups: &[Group], modified: bool) -> Result<Copied, String> {
        let source = &self.items[self.shown].current.params;
        let current = serde_json::to_value(source).map_err(|e| e.to_string())?;
        let defaults = serde_json::to_value(&self.items[self.shown].defaults.params).map_err(|e| e.to_string())?;
        let mut fields = BTreeSet::new();
        for group in groups {
            if group.fields().is_empty() {
                return Err(format!("{} has no supported settings", group.label()));
            }
            for field in group.fields() {
                if !modified || current.get(*field) != defaults.get(*field) {
                    fields.insert((*field).to_owned());
                }
            }
        }
        Ok(Copied { source: source.clone(), fields })
    }
    pub(crate) fn paste(&mut self, copy: &Copied) -> Result<bool, String> {
        let supported: BTreeSet<_> = Group::ALL.iter().flat_map(|g| g.fields().iter().copied()).collect();
        if copy.fields.iter().any(|f| !supported.contains(f.as_str())) {
            return Err("copied RAW settings contain an unsupported field".into());
        }
        let mut planned: Vec<_> = self.items.iter().map(|i| i.current.clone()).collect();
        for at in self.selected() {
            planned[at].params = copy_fields(&copy.source, &planned[at].params, &copy.fields)?;
            if planned.iter().fold(0usize, |n, i| n.saturating_add(i.bytes())) > MAX_STATE {
                return Err("RAW settings exceed the workspace memory allowance".into());
            }
        }
        self.apply(planned)
    }
    pub(crate) fn reset(&mut self, to_open: bool) -> Result<bool, String> {
        let mut planned: Vec<_> = self.items.iter().map(|i| i.current.clone()).collect();
        for at in self.selected() {
            planned[at] = if to_open { self.items[at].opening.clone() } else { self.items[at].defaults.clone() };
        }
        self.apply(planned)
    }
    pub(crate) fn previous(&mut self, previous: &CameraRaw) -> Result<bool, String> {
        let fields = Group::ALL.iter().flat_map(|g| g.fields().iter().map(|s| (*s).to_owned())).collect();
        self.paste(&Copied { source: previous.clone(), fields })
    }
    pub(crate) fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else { return false };
        self.history_bytes = self.history_bytes.saturating_sub(previous.bytes);
        let current = self.snapshot();
        self.trim_history(current.bytes);
        self.history_bytes = self.history_bytes.saturating_add(current.bytes);
        self.redo.push(current);
        for (item, value) in self.items.iter_mut().zip(previous.items) {
            item.current = value;
        }
        true
    }
    pub(crate) fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.history_bytes = self.history_bytes.saturating_sub(next.bytes);
        let current = self.snapshot();
        self.trim_history(current.bytes);
        self.history_bytes = self.history_bytes.saturating_add(current.bytes);
        self.undo.push(current);
        for (item, value) in self.items.iter_mut().zip(next.items) {
            item.current = value;
        }
        true
    }
}
fn copy_fields(from: &CameraRaw, onto: &CameraRaw, fields: &BTreeSet<String>) -> Result<CameraRaw, String> {
    let source = serde_json::to_value(from).map_err(|e| e.to_string())?;
    let mut dest = serde_json::to_value(onto).map_err(|e| e.to_string())?;
    let object = dest.as_object_mut().ok_or("RAW settings must be an object")?;
    for field in fields {
        let value = source.get(field).ok_or_else(|| format!("unknown RAW setting {field}"))?;
        object.insert(field.clone(), value.clone());
    }
    serde_json::from_value::<CameraRaw>(dest).map_err(|e| e.to_string())
}
#[cfg(test)]
#[path = "camera_raw_workspace_tests.rs"]
mod tests;
