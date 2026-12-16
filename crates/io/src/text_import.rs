//! Type layers read from a file, made ready for the canvas and the panels.

use imagenor_doc::{Document, Layer, LayerContent, TextLayer};

/// Largest type raster the import draws on its own (pixels). The model comes from an untrusted
/// file: an absurd type size, scale or box must not make opening it allocate gigabytes (the
/// renderer's own guard is far larger). A layer over it keeps empty pixels, as before, until
/// it is edited.
pub(crate) const MAX_RENDER_PIXELS: u64 = 64 * 1024 * 1024;

/// Renders `t` from its model unless its ink would exceed [`MAX_RENDER_PIXELS`].
fn render_bounded(
    eng: &mut imagenor_text::TextEngine,
    t: &mut TextLayer,
    dpi: f32,
    format: imagenor_color::PixelFormat,
    allowance: &mut Option<(u64, u64)>,
) -> Result<(), crate::IoError> {
    let layout = eng.layout(t, dpi);
    let warp = imagenor_text::render::layout_deform(&layout, t);
    let ink = imagenor_text::render::ink_rect_warped(&layout, &t.transform, warp.as_ref());
    if u64::from(ink.width()).saturating_mul(u64::from(ink.height())) > MAX_RENDER_PIXELS {
        t.cache = Some(imagenor_raster::Surface::new(imagenor_color::PixelFormat { alpha: true, ..format }));
        return Ok(());
    }
    if let Some((remaining, limit)) = allowance {
        let (w, h) = (u64::from(ink.width()), u64::from(ink.height()));
        let fmt = imagenor_color::PixelFormat { alpha: true, ..format };
        let nx = if w == 0 { 0 } else { ((i64::from(ink.x1) - 1).div_euclid(256) - i64::from(ink.x0).div_euclid(256) + 1) as u64 };
        let ny = if h == 0 { 0 } else { ((i64::from(ink.y1) - 1).div_euclid(256) - i64::from(ink.y0).div_euclid(256) + 1) as u64 };
        let tiles = nx.saturating_mul(ny).saturating_mul(256 * 256).saturating_mul(fmt.bytes_per_pixel() as u64);
        let required = tiles.saturating_add(w.saturating_mul(h).saturating_mul(16));
        if required > *remaining {
            return Err(crate::IoError::PixelBudget { required: limit.saturating_sub(*remaining).saturating_add(required), limit: *limit });
        }
        *remaining = remaining.saturating_sub(tiles);
    }
    let r = imagenor_text::render::rasterize_warped(&layout, &t.transform, format, t.antialias, warp.as_ref());
    t.cache = Some(r.surface);
    Ok(())
}

/// Prepares the type layers of a document that was just imported:
/// - a run whose font came as a PostScript name (PSD files) gets the installed family that name
///   resolves to, as the layout does, so Missing Fonts and the Character panel see the real
///   family (`CCWildWords-Regular` is the family "CCWildWords", not the guessed "CC Wild Words");
/// - a type layer without pixels (ag-psd, GIMP and other writers leave the image data out and
///   let Photoshop re-render on open) is rendered from its model, instead of staying empty
///   until it is edited.
pub(crate) fn prepare(doc: &mut Document, txt2: Option<&imagenor_text::engine_data::Value>) {
    // With no caller budget the inner routine retains the existing renderer limits and cannot
    // produce a PixelBudget error.
    let _ = prepare_with_budget(doc, txt2, 0);
}

pub(crate) fn prepare_with_budget(doc: &mut Document, txt2: Option<&imagenor_text::engine_data::Value>, limit: u64) -> Result<(), crate::IoError> {
    let mut allowance = if limit == 0 {
        None
    } else {
        let held = crate::pixel_budget::document_bytes(doc);
        crate::pixel_budget::check(held, limit)?;
        Some((limit.saturating_sub(held), limit))
    };
    fn visit(
        layers: &mut [Layer],
        eng: &mut imagenor_text::TextEngine,
        dpi: f32,
        format: imagenor_color::PixelFormat,
        txt2: Option<&imagenor_text::engine_data::Value>,
        allowance: &mut Option<(u64, u64)>,
    ) -> Result<(), crate::IoError> {
        for l in layers {
            match &mut l.content {
                LayerContent::Text(t) => {
                    let mut changed = false;
                    for r in &mut t.runs {
                        if let Some(ps) = r.style.postscript_name.clone()
                            && !eng.fonts.faces(&r.style.font_family).iter().any(|f| f.postscript_name.as_deref() == Some(&ps))
                        {
                            let f = eng.fonts.resolve_postscript(&ps);
                            // Keep installed families, including legacy names whose faces are
                            // indexed under a typographic family. An exact face may recover a
                            // truncated hyphenated family; a heuristic only fills a missing one.
                            let installed = eng.fonts.has_family(&r.style.font_family);
                            let exact_recovery =
                                f.exact && (!installed || f.family.strip_prefix(&r.style.font_family).is_some_and(|suffix| suffix.starts_with('-')));
                            if exact_recovery || (!installed && eng.fonts.has_family(&f.family)) {
                                r.style.font_family = f.family;
                                r.style.weight = f.weight;
                                r.style.italic = f.italic;
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        t.sync_summary();
                    }
                    imagenor_text::psd::refine_legacy_point_origin(t, dpi, eng, txt2);
                    if t.cache.is_none() {
                        render_bounded(eng, t, dpi, format, allowance)?;
                    }
                }
                LayerContent::Group(g) => visit(&mut g.children, eng, dpi, format, txt2, allowance)?,
                _ => {}
            }
        }
        Ok(())
    }
    let dpi = doc.resolution_dpi;
    let format = doc.pixel_format();
    let mut eng = imagenor_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    visit(&mut doc.layers, &mut eng, dpi, format, txt2, &mut allowance)
}
