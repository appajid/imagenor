//! Shared PDF/X save parameters, adapted from upstream #8086.
use crate::{EngineError, Result};
use imagenor_color::ColorMode;
use imagenor_doc::Document;
use serde_json::Value;
use std::sync::Arc;
/// The PDF/X-1a a save's params ask for, before its profile is resolved: `"pdfStandard":
/// "none" | "x1a2001"`, `"pdfOutputProfile"` (a built-in id, `working-cmyk`, `document` or an
/// `.icc`/`.icm` path; unset, the document's own CMYK profile, else the working CMYK) and
/// `"pdfBleedMm"` (0–50, the bleed already inside the document). `None` for a plain PDF. Shared by
/// every save that takes it (the engine's commands, the app's Save As and recorded actions).
#[derive(Clone, Debug, PartialEq)]
pub struct PdfParams {
    pub profile: Option<String>,
    pub bleed_mm: f64,
}

impl PdfParams {
    /// Adds these choices to a recorded save step.
    pub fn record(&self, step: &mut Value) {
        step["pdfStandard"] = "x1a2001".into();
        if let Some(profile) = &self.profile {
            step["pdfOutputProfile"] = profile.as_str().into();
        }
        if self.bleed_mm > 0.0 {
            step["pdfBleedMm"] = self.bleed_mm.into();
        }
    }
}

/// The [`PdfParams`] in `p`; anything malformed is a bad parameter of command `cmd`.
pub fn pdf_params(p: &Value, cmd: &str) -> Result<Option<PdfParams>> {
    let bad = |msg: String| EngineError::BadParams { cmd: cmd.into(), msg };
    let x1a = match p.get("pdfStandard") {
        None | Some(Value::Null) => false,
        Some(v) => match v.as_str() {
            Some("none") => false,
            Some("x1a2001") => true,
            _ => return Err(bad(format!("`pdfStandard` must be \"none\" or \"x1a2001\", got {v}"))),
        },
    };
    let profile = match p.get("pdfOutputProfile") {
        None | Some(Value::Null) => None,
        Some(Value::String(spec)) if !spec.is_empty() => Some(spec.clone()),
        Some(v) => return Err(bad(format!("`pdfOutputProfile` must be a profile id or path, got {v}"))),
    };
    let bleed_mm = match p.get("pdfBleedMm") {
        None | Some(Value::Null) => 0.0,
        Some(v) => v.as_f64().filter(|b| (0.0..=50.0).contains(b)).ok_or_else(|| bad(format!("`pdfBleedMm` must be 0 to 50, got {v}")))?,
    };
    if !x1a {
        if profile.is_some() || bleed_mm > 0.0 {
            return Err(bad("`pdfOutputProfile` and `pdfBleedMm` need `\"pdfStandard\": \"x1a2001\"`".into()));
        }
        return Ok(None);
    }
    Ok(Some(PdfParams { profile, bleed_mm }))
}

/// [`PdfParams`] with the output profile and the colour settings taken from a session, ready for
/// any document saved with them.
#[derive(Clone, Debug)]
pub struct PdfRequest {
    /// `None`: the document's own CMYK profile, else `working`.
    output: Option<Arc<imagenor_cms::Profile>>,
    working: Arc<imagenor_cms::Profile>,
    intent: imagenor_cms::Intent,
    bpc: bool,
    bleed_mm: f64,
}

impl PdfRequest {
    /// Resolves profiles under the requesting session's existing file authority.
    pub fn resolve_for_session(session: &crate::Session, params: &PdfParams) -> Result<Self> {
        let _scope = crate::jobs::render_authorization_scope(session.authorize);
        Self::resolve(&session.color, params)
    }

    pub fn resolve(color: &crate::color_cmds::ColorState, params: &PdfParams) -> Result<Self> {
        let output = match params.profile.as_deref() {
            None | Some("document") => None,
            Some(spec) => {
                crate::jobs::authorize_render_command("edit.profileInfo", &serde_json::json!({"profile":spec}))?;
                Some(color.resolve(spec, None, Some(ColorMode::Cmyk))?)
            }
        };
        let working = match &output {
            Some(profile) => profile.clone(),
            None => {
                crate::jobs::authorize_render_command("edit.profileInfo", &serde_json::json!({"profile":"working-cmyk"}))?;
                color.working(ColorMode::Cmyk)
            }
        };
        Ok(PdfRequest { output, working, intent: color.settings.intent(), bpc: color.settings.bpc, bleed_mm: params.bleed_mm })
    }

    /// The PDF/X-1a options for saving `doc`.
    pub fn options_for(&self, doc: &Document) -> imagenor_io::PdfOptions {
        let dest = match &self.output {
            Some(p) => p.clone(),
            None if doc.mode == ColorMode::Cmyk => crate::color_cmds::document_profile(doc),
            None => self.working.clone(),
        };
        pdf_x1a_options(doc, &dest, self.intent, self.bpc, self.bleed_mm)
    }
}

/// PDF/X-1a:2001 to the output condition `dest` for `doc`: a gray document, or a CMYK one already
/// in that condition, keeps its numbers; anything else is converted from the document's profile
/// (the PDF writer refuses a `dest` that isn't an ICC v2 CMYK profile).
pub fn pdf_x1a_options(doc: &Document, dest: &imagenor_cms::Profile, intent: imagenor_cms::Intent, bpc: bool, bleed_mm: f64) -> imagenor_io::PdfOptions {
    let src = crate::color_cmds::document_profile(doc);
    let same = doc.mode == ColorMode::Grayscale || (doc.mode == ColorMode::Cmyk && src.to_bytes() == dest.to_bytes());
    imagenor_io::PdfOptions {
        x1a: Some(imagenor_io::PdfX1a {
            profile: dest.to_bytes(),
            source: (!same).then(|| src.to_bytes()),
            intent,
            bpc,
            bleed_pt: bleed_mm.max(0.0) * 72.0 / 25.4,
        }),
    }
}
