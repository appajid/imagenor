//! Channel display on the canvas: alpha / Quick Mask colour overlays, spot inks printed over the
//! composite, single colour channel views (grayscale) and hidden colour channels.
//!
//! The document composite (GPU or CPU) is untouched. When the Channels panel shows anything other
//! than the plain composite, one extra texture is drawn over it: transparent overlay pixels when
//! the composite stays visible, an opaque picture with hidden colour channels. Visible spot
//! channels of an RGB or CMYK document print over the sampled composite where they have ink
//! (opaque, through the canvas display transform); elsewhere the texture stays transparent, so the
//! normal canvas shows. This is a screen approximation, not a press proof: each ink is its stored
//! display colour blended by the Multichannel overprint formula (multiply at solidity 0, cover at
//! solidity 1) over the sampled composite. A solo spot (all colour channels hidden) shows as its
//! grayscale values instead. The texture is keyed by document revision, view state and display, and
//! updated per damage rectangle while painting, so nothing is recomposited per frame.

use std::borrow::Cow;

use egui::{Color32, TextureOptions};
use imagenor_doc::{AlphaChannel, ColorMode, Document};
use imagenor_engine::channel_cmds::{ChannelView, color_count};
use imagenor_engine::mask_view_cmds::MaskViewMode;
use imagenor_geom::Rect;
use imagenor_raster::{Surface, from_rgba, to_rgba};

use crate::ImagenorApp;

/// Largest overlay texture side; bigger documents show a downsampled overlay.
const MAX_SIDE: u32 = 4096;
/// Limit the sampled float composite to 128 MiB across open documents.
const MAX_COMPOSITE_CACHE_PIXELS: usize = 8 * 1024 * 1024;

struct SampledComposite {
    revision: u64,
    /// `revision` minus the view-only part: what the pixels depend on.
    content: u64,
    preview_key: u64,
    factor: u32,
    pixels: Vec<[f32; 4]>,
}

struct CompositeSource<'a> {
    cached: Option<&'a [[f32; 4]]>,
    fresh: &'a mut Option<Vec<[f32; 4]>>,
    /// What printed spot inks go through on their way to the screen.
    screen: &'a Screen,
}

pub struct Cache {
    revision: u64,
    key: u64,
    /// The canvas document shown by a live stroke (0 is the committed document).
    pub(crate) preview_key: u64,
    factor: u32,
    /// False while the plain composite shows: the texture is kept (so toggling a view back on
    /// reuses its allocation) but its pixels are stale.
    valid: bool,
    /// `None` while the view draws nothing over the canvas (visible spot channels without ink).
    tex: Option<egui::TextureHandle>,
    source: Option<SampledComposite>,
}

fn sample(s: &Surface, r: Rect, factor: u32) -> Vec<f32> {
    let (w, h) = (r.width().div_ceil(factor), r.height().div_ceil(factor));
    if factor == 1 {
        let mut v = Vec::new();
        s.read_region_into(r, &mut v);
        let ch = s.channels();
        return if ch > 1 { v.chunks_exact(ch).map(|p| p[0]).collect() } else { v };
    }
    let mut out = Vec::with_capacity((w * h) as usize);
    let mut row = vec![0.0f32; w as usize];
    for y in 0..h {
        s.sample_row_strided(r.y0 + (y * factor) as i32, r.x0, factor as i32, 0, &mut row);
        out.extend_from_slice(&row);
    }
    out
}

/// How the view draws what it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Single colour channels tinted instead of grayscale (Photoshop's "Show Channels in Color").
    pub in_color: bool,
    /// The layer mask rubylith's colour and opacity (0..1): Layer Mask Display Options.
    pub mask_rgb: [f32; 3],
    pub mask_opacity: f32,
}

impl Default for Look {
    /// Photoshop's: grayscale channels, a red rubylith at 50 %.
    fn default() -> Self {
        Self { in_color: false, mask_rgb: AlphaChannel::DEFAULT_COLOR.to_rgb(), mask_opacity: 0.5 }
    }
}

impl Look {
    /// The current preferences of `s`.
    pub fn of(s: &imagenor_engine::Session) -> Self {
        let p = s.prefs();
        Self { in_color: p.interface.show_channels_in_color, mask_rgb: p.layer_mask_overlay.rgb(), mask_opacity: p.layer_mask_overlay.alpha() }
    }
}

/// Sample the document's native CMYK inks over white paper, in bounded bands.
/// RGB separation would lose ink identity (100/100/100/0 black has no K).
pub(crate) fn ink_samples(doc: &Document, xs: &[i32], ys: &[i32]) -> Vec<[f32; 4]> {
    let (Some(&x0), Some(&last)) = (xs.first(), xs.last()) else { return Vec::new() };
    let Some(x1) = last.checked_add(1) else { return Vec::new() };
    let Some(width) = x1.checked_sub(x0).filter(|w| *w > 0) else { return Vec::new() };
    if doc.mode != ColorMode::Cmyk || !xs.is_sorted() || !ys.is_sorted() {
        return Vec::new();
    }
    let fmt = imagenor_color::PixelFormat { alpha: false, ..doc.pixel_format() };
    let rows = imagenor_compose::band_rows_for(width as u32, 0).max(1);
    let mut out = Vec::new();
    let mut remaining = ys;
    let mut row = Vec::new();
    while let Some(&y0) = remaining.first() {
        let count = remaining.iter().take_while(|&&y| y < y0.saturating_add(rows)).count().max(1);
        let (band_ys, rest) = remaining.split_at(count);
        let Some(y1) = band_ys.last().and_then(|y| y.checked_add(1)) else { return Vec::new() };
        let inks = imagenor_compose::composite_to_surface(doc, Rect::new(x0, y0, x1, y1), fmt, Some([1.0; 3]));
        for &y in band_ys {
            inks.read_region_into(Rect::new(x0, y, x1, y.saturating_add(1)), &mut row);
            for &x in xs {
                let offset = (i64::from(x) - i64::from(x0)) as usize;
                if let Some(p) = offset.checked_mul(4).and_then(|o| row.get(o..o.saturating_add(4))) {
                    out.push([p[0], p[1], p[2], p[3]]);
                }
            }
        }
        remaining = rest;
    }
    out
}

/// What the canvas does to composite values on their way to the screen: the sRGB encoding of
/// linear composites, then the monitor transform (with the soft proof under View › Proof Colors).
/// Spot inks printed over the composite go through it, so they match the canvas around them.
#[derive(Clone, Default)]
pub struct Screen {
    pub encode_srgb: bool,
    pub transform: Option<std::sync::Arc<imagenor_cms::Transform>>,
}

impl Screen {
    /// How the canvas shows `doc` on `display` (`None`: the main window's).
    pub fn of(app: &ImagenorApp, doc: &Document, display: Option<u32>) -> Screen {
        let color = &app.session.color;
        let display = display.or(color.main_display);
        let Ok(d) = color.canvas_display_for(doc, display) else { return Screen::default() };
        let proof = color.proof_ref(doc.id).is_some_and(|p| p.enabled);
        let transform = if proof || d.transform.is_some() { color.display_transform_for(doc, display).ok() } else { None };
        Screen { encode_srgb: d.encode_srgb, transform }
    }

    /// A key that changes with [`Screen::of`].
    pub fn key(app: &ImagenorApp, doc: &Document, display: Option<u32>) -> u64 {
        let color = &app.session.color;
        color.display_signature_for(doc, display.or(color.main_display))
    }

    /// Opaque composite pixels `px` as monitor values.
    fn apply(&self, px: &mut [[f32; 4]]) {
        if self.encode_srgb {
            for p in px.iter_mut() {
                for v in &mut p[..3] {
                    *v = imagenor_color::convert::linear_to_srgb(v.clamp(0.0, 1.0));
                }
            }
        }
        if let Some(t) = &self.transform {
            t.apply(px.as_flattened_mut(), 4);
        }
    }
}

/// Native CMYK inks, or RGBA for other modes (over white, like Photoshop's channel views) at `factor` stride.
/// Render in bands instead of allocating a full-resolution float composite to sample a preview.
fn composite(doc: &Document, r: Rect, factor: u32) -> Vec<[f32; 4]> {
    if doc.mode == ColorMode::Cmyk {
        let step = factor.max(1) as usize;
        return ink_samples(doc, &(r.x0..r.x1).step_by(step).collect::<Vec<_>>(), &(r.y0..r.y1).step_by(step).collect::<Vec<_>>());
    }
    let (w, h) = (r.width().div_ceil(factor), r.height().div_ceil(factor));
    // A downsampled document (#10249): the whole canvas at `factor` from a proxy picks the same
    // pixels (`downsample` keeps every factor-th one) for ~1/factor² of the compositing.
    if factor > 1 && r == doc.bounds() && proxy_matches(doc) {
        // Only Multichannel composites read the extra channels; the selection and Quick Mask
        // never show in a composite. Left out, they cost nothing to shrink.
        let mut layers_only = doc.clone();
        if doc.mode != ColorMode::Multichannel {
            layers_only.channels.clear();
        }
        layers_only.selection = None;
        layers_only.quick_mask = None;
        let p = imagenor_compose::proxy::proxy_document(&layers_only, factor);
        let mut out = Vec::with_capacity((w * h) as usize);
        let _ = imagenor_compose::render_bands(&p, Rect::new(0, 0, w as i32, h as i32), 0, |band| -> Result<(), ()> {
            out.extend(band.px.iter().map(|p| {
                let a = p[3].clamp(0.0, 1.0);
                [p[0] * a + 1.0 - a, p[1] * a + 1.0 - a, p[2] * a + 1.0 - a, 1.0]
            }));
            Ok(())
        });
        if out.len() == (w * h) as usize {
            return out;
        }
    }
    composite_sampled(doc, r, factor)
}

fn composite_sampled(doc: &Document, r: Rect, factor: u32) -> Vec<[f32; 4]> {
    if doc.mode == ColorMode::Cmyk {
        return composite(doc, r, factor);
    }
    let (w, h) = (r.width().div_ceil(factor), r.height().div_ceil(factor));
    let mut out = Vec::with_capacity((w * h) as usize);
    let f = factor as i32;
    let _ = imagenor_compose::render_bands(doc, r, 0, |band| -> Result<(), ()> {
        let first = band.rect.y0 + (r.y0 - band.rect.y0).rem_euclid(f);
        for y in (first..band.rect.y1).step_by(factor as usize) {
            for x in (r.x0..r.x1).step_by(factor as usize) {
                let p = band.get(x, y);
                let a = p[3].clamp(0.0, 1.0);
                out.push([p[0] * a + 1.0 - a, p[1] * a + 1.0 - a, p[2] * a + 1.0 - a, 1.0]);
            }
        }
        Ok(())
    });
    out
}

/// The samples of `r` (see [`composite`]): `cached` when it matches, else rendered, and kept in
/// `computed` for the cache when that is not too big.
fn composite_px<'a>(doc: &Document, r: Rect, factor: u32, cached: Option<&'a [[f32; 4]]>, computed: &mut Option<Vec<[f32; 4]>>) -> Cow<'a, [[f32; 4]]> {
    let n = r.width().div_ceil(factor) as usize * r.height().div_ceil(factor) as usize;
    if let Some(px) = cached.filter(|px| px.len() == n) {
        return Cow::Borrowed(px);
    }
    let px = composite(doc, r, factor);
    if n <= MAX_COMPOSITE_CACHE_PIXELS {
        *computed = Some(px.clone());
    }
    Cow::Owned(px)
}

/// The samples of `r` (see [`composite`]) at the grid indices `inked` (ascending), in that order.
/// A few inked pixels of a big document render just their bounding box; when that costs no less
/// than the whole composite (a proxy renders it at about 1/factor² of the pixels), the whole one
/// is used, from `cached` or rendered and kept in `computed` for the cache.
fn composite_at(doc: &Document, r: Rect, factor: u32, inked: &[usize], cached: Option<&[[f32; 4]]>, computed: &mut Option<Vec<[f32; 4]>>) -> Vec<[f32; 4]> {
    let w = r.width().div_ceil(factor) as usize;
    let n = w * r.height().div_ceil(factor) as usize;
    let pick = |px: &[[f32; 4]]| -> Vec<[f32; 4]> { inked.iter().filter_map(|&k| px.get(k).copied()).collect() };
    if let Some(px) = cached.filter(|px| px.len() == n) {
        return pick(px);
    }
    let (Some(&first), Some(&last)) = (inked.first(), inked.last()) else { return Vec::new() };
    if w == 0 {
        return Vec::new();
    }
    // The inked samples' bounding box, in samples, then in document pixels (on the same grid).
    let (bx0, bx1) = inked.iter().fold((usize::MAX, 0), |(lo, hi), &k| (lo.min(k % w), hi.max(k % w + 1)));
    let (by0, by1) = (first / w, last / w + 1);
    let f = factor as usize;
    let at = |o: i32, s: usize| o.saturating_add((s * f) as i32);
    let area = Rect::new(at(r.x0, bx0), at(r.y0, by0), at(r.x0, bx1 - 1).saturating_add(1).min(r.x1), at(r.y0, by1 - 1).saturating_add(1).min(r.y1));
    let proxy = doc.mode != ColorMode::Cmyk && factor > 1 && r == doc.bounds() && proxy_matches(doc);
    let whole_cost = r.size().area() / if proxy { u64::from(factor) * u64::from(factor) } else { 1 };
    if area.size().area() < whole_cost {
        let (px, bw) = (composite_sampled(doc, area, factor), bx1 - bx0);
        return inked.iter().filter_map(|&k| px.get((k / w - by0) * bw + k % w - bx0).copied()).collect();
    }
    pick(&composite_px(doc, r, factor, None, computed))
}

/// Whether `v` prints spot inks of `doc` over its composite, through the [`Screen`].
fn prints_inks(doc: &Document, v: &ChannelView) -> bool {
    let colors = color_count(doc);
    v.visible_colors(colors) == colors && (0..doc.channels.len()).any(|i| v.alpha_shown(i) && imagenor_compose::multichannel::is_overprint_spot(doc, i))
}

/// Whether a proxy composite picks the full composite's pixels: no layer effects or vector masks
/// ([`proxy_faithful`](imagenor_compose::proxy::proxy_faithful)), no feathered masks, whose
/// radius is in document pixels, and no pattern fills, whose tiles keep their size on a proxy
/// unless a cache of the same fill is shrunk with it.
fn proxy_matches(doc: &Document) -> bool {
    use imagenor_doc::{Fill, LayerContent};
    // A stack, not recursion: groups can nest deeply. Hidden layers (and what they hold) are not
    // composited, so they don't count.
    let mut stack: Vec<&imagenor_doc::Layer> = doc.layers.iter().filter(|l| l.visible).collect();
    while let Some(l) = stack.pop() {
        if imagenor_compose::masks::has_feather(l) {
            return false;
        }
        if let LayerContent::Fill(fill @ Fill::Pattern { .. }) = &l.content
            && l.fill_cache.as_ref().is_none_or(|c| c.fill != *fill)
        {
            return false;
        }
        if let LayerContent::Group(g) = &l.content {
            stack.extend(g.children.iter().filter(|c| c.visible));
        }
    }
    imagenor_compose::proxy::proxy_faithful(doc)
}

/// The channel view of `r` (document pixels, sampled every `factor` px) as premultiplied pixels,
/// or `None` when the plain composite is all there is to show.
pub fn render(doc: &Document, v: &ChannelView, r: Rect, factor: u32, look: Look, active: Option<imagenor_doc::LayerId>) -> Option<Vec<Color32>> {
    let mut unused = None;
    render_with_source(doc, v, r, factor, look, active, CompositeSource { cached: None, fresh: &mut unused, screen: &Screen::default() })
}

fn render_with_source(
    doc: &Document,
    v: &ChannelView,
    r: Rect,
    factor: u32,
    look: Look,
    active: Option<imagenor_doc::LayerId>,
    source: CompositeSource<'_>,
) -> Option<Vec<Color32>> {
    if v.is_plain(doc) || r.is_empty() {
        return None;
    }
    let in_color = look.in_color;
    let (mask_rgb, mask_opacity) = (look.mask_rgb, look.mask_opacity.clamp(0.0, 1.0));
    let layer_mask = v.shown_layer_mask(doc);
    // ⌥-click mask view (#196): the pixel mask alone, in grayscale (white reveals); ⇧⌥ with
    // nothing else shown: just the rubylith. Use the compositor's cached feather for the pixel
    // mask, but leave vector masks out: this view targets the pixel mask channel by itself.
    let feathered_mask = v
        .layer_mask
        .and_then(|view| doc.layer(view.layer))
        .filter(|layer| layer.mask.as_ref().is_some_and(|mask| mask.enabled && imagenor_compose::masks::feather_sigma(mask.feather) > 0.0))
        .and_then(|layer| {
            let mut pixel_mask_layer = layer.clone();
            pixel_mask_layer.vector_mask = None;
            imagenor_compose::masks::combined_mask(&pixel_mask_layer, doc.bounds())
        });
    let shown_mask = layer_mask.map(|(m, mode)| (feathered_mask.as_ref().unwrap_or(&m.surface), mode));
    let only_mask = ChannelView { layer_mask: None, ..v.clone() }.is_plain(doc);
    match shown_mask {
        Some((m, MaskViewMode::Gray)) => return Some(mask_px(m, r, factor, |g| Color32::from_gray(q(g)))),
        Some((m, MaskViewMode::Overlay)) if only_mask => {
            let c = mask_rgb;
            return Some(mask_px(m, r, factor, |g| {
                let a = mask_opacity * (1.0 - g.clamp(0.0, 1.0));
                Color32::from_rgba_premultiplied(q(c[0] * a), q(c[1] * a), q(c[2] * a), q(a))
            }));
        }
        _ => {}
    }
    let colors = color_count(doc);
    let vis = v.visible_colors(colors);
    let (w, h) = (r.width().div_ceil(factor), r.height().div_ceil(factor));
    let n = (w * h) as usize;
    let mut overlays: Vec<usize> = (0..doc.channels.len()).filter(|i| v.alpha_shown(*i)).collect();
    let gray = |s: &Surface| sample(s, r, factor).into_iter().map(|g| [g, g, g, 1.0]).collect();
    // The sampled composite over white: the cached one when it matches, else rendered here (and
    // handed back to the cache).
    let mut computed = None;
    // Spot inks preview with Color Settings › Spot's dot gain, as Photoshop shows them.
    let gain = imagenor_compose::multichannel::spot_dot_gain();
    // Visible spot channels of an RGB or CMYK document print over the picture as inks, in panel
    // order, before the alpha channel and Quick Mask tints.
    let spots: Vec<(imagenor_compose::multichannel::Ink, Vec<f32>)> = if vis > 0 {
        let spot_ids: Vec<usize> = overlays.iter().copied().filter(|&i| imagenor_compose::multichannel::is_overprint_spot(doc, i)).collect();
        overlays.retain(|i| !spot_ids.contains(i));
        // The ink colours are converted once per render, and only when there are inks to print.
        let space = (!spot_ids.is_empty()).then(|| imagenor_compose::multichannel::InkSpace::of(doc));
        space.iter().flat_map(|space| spot_ids.iter().filter_map(|&i| doc.channels.get(i)).map(|ch| (space.ink(ch), sample(&ch.surface, r, factor)))).collect()
    } else {
        Vec::new()
    };
    // Over the whole composite, spot inks print (#10249) only where they have ink.
    let inked: Vec<usize> = if vis == colors && !spots.is_empty() {
        (0..n).filter(|&k| spots.iter().any(|(_, vals)| vals.get(k).is_some_and(|v| *v > 0.0))).collect()
    } else {
        Vec::new()
    };
    // No ink, and no alpha channel, Quick Mask or layer mask shown over the composite: nothing to
    // draw, so no all-transparent texture either.
    if vis == colors && inked.is_empty() && overlays.is_empty() && (doc.quick_mask.is_none() || v.quick_mask_hidden) && shown_mask.is_none() {
        return None;
    }
    // Premultiplied RGBA accumulator. With no colour channel left, the channel being edited
    // (alpha, spot, Quick Mask, or layer mask) is the picture — grayscale, not a rubylith over nothing.
    let mut solo_quick = false;
    let mut solo_mask = false;
    let mut out: Vec<[f32; 4]> = if vis == 0 {
        if !overlays.is_empty() {
            let first = overlays.remove(0);
            gray(&doc.channels.get(first)?.surface)
        } else if let Some(q) = doc.quick_mask.as_ref().filter(|_| !v.quick_mask_hidden) {
            solo_quick = true;
            gray(&q.surface)
        } else if let Some((m, _)) = shown_mask {
            solo_mask = true;
            gray(m)
        } else {
            let m = active.and_then(|id| doc.layer(id)).and_then(|l| l.mask.as_ref())?;
            solo_mask = true;
            gray(&m.surface)
        }
    } else if vis < colors {
        let fmt = doc.pixel_format();
        let mode = fmt.mode;
        let shown: Vec<usize> = (0..colors).filter(|k| v.color_visible(*k)).collect();
        let pixels = composite_px(doc, r, factor, source.cached, &mut computed);
        let space = imagenor_compose::cmyk_space(doc);
        imagenor_color::convert::with_cmyk_space(space.as_ref(), || {
            pixels
                .iter()
                .copied()
                .map(|rgba| {
                    let mut native = if mode == ColorMode::Cmyk { rgba.into_iter().chain(fmt.alpha.then_some(1.0)).collect() } else { from_rgba(&fmt, rgba) };
                    if shown.len() == 1 && !in_color {
                        let x = native[shown[0]];
                        // Ink channels read dark where there is ink.
                        let g = if mode == ColorMode::Cmyk { 1.0 - x } else { x };
                        return [g, g, g, 1.0];
                    }
                    for (k, x) in native[..colors].iter_mut().enumerate() {
                        if !v.color_visible(k) {
                            // Hidden channels contribute nothing (Lab: neutral a/b, and a neutral
                            // Lightness under Show Channels in Color, so an isolated a/b channel
                            // tints over mid gray instead of black, as Photoshop does).
                            *x = if mode == ColorMode::Lab && (k > 0 || in_color) { 0.5 } else { 0.0 };
                        }
                    }
                    let c = to_rgba(&fmt, &native);
                    [c[0], c[1], c[2], 1.0]
                })
                .collect()
        })
    } else {
        vec![[0.0; 4]; n]
    };
    if !inked.is_empty() {
        // The inked pixels become the opaque printed picture, the rest stay transparent so the
        // normal canvas (display LUT, proofing, full resolution) shows. Only the inked area of the
        // composite is rendered.
        let mut printed = composite_at(doc, r, factor, &inked, source.cached, &mut computed);
        if printed.len() == inked.len() {
            // The shared cache holds native CMYK inks for partial channel views (#9940).
            // Convert only the printed samples to RGB, once, through this document's profile.
            if doc.mode == ColorMode::Cmyk {
                let space = imagenor_compose::cmyk_space(doc);
                let fmt = imagenor_color::PixelFormat { alpha: false, ..doc.pixel_format() };
                imagenor_color::convert::with_cmyk_space(space.as_ref(), || {
                    for p in &mut printed {
                        *p = to_rgba(&fmt, p);
                    }
                });
            }
            for (ink, vals) in &spots {
                ink.apply_with_gain(&mut printed, inked.iter().map(|&k| vals.get(k).copied().unwrap_or(0.0)), gain);
            }
            source.screen.apply(&mut printed);
            for (&k, p) in inked.iter().zip(printed) {
                if let Some(o) = out.get_mut(k) {
                    *o = p;
                }
            }
        }
    } else if vis < colors {
        for (ink, vals) in &spots {
            ink.apply_with_gain(&mut out, vals.iter().copied(), gain);
        }
    }
    *source.fresh = computed;
    let overlays: Vec<&AlphaChannel> = overlays.into_iter().filter_map(|i| doc.channels.get(i)).collect();
    // Rubylith: `color` at `opacity` × coverage over the accumulated pixels.
    let mut tint = |values: Vec<f32>, color: imagenor_color::Color, opacity: f32, coverage: &dyn Fn(f32) -> f32| {
        let c = color.to_rgb();
        for (o, val) in out.iter_mut().zip(values) {
            let a = (coverage(val.clamp(0.0, 1.0)) * opacity).clamp(0.0, 1.0);
            for j in 0..3 {
                o[j] = c[j] * a + o[j] * (1.0 - a);
            }
            o[3] = a + o[3] * (1.0 - a);
        }
    };
    let quick = doc.quick_mask.as_ref().filter(|_| !v.quick_mask_hidden && !solo_quick);
    for ch in overlays.into_iter().chain(quick) {
        // Spot channels reach here only in Multichannel documents, whose composite already prints
        // them: they show more solid as solidity rises.
        let (color, opacity) = match ch.spot {
            Some((ink, solidity)) => (ink, 0.5 + 0.5 * solidity),
            None => (ch.color, ch.opacity),
        };
        if ch.spot.is_some() {
            tint(sample(&ch.surface, r, factor), color, opacity, &|x| imagenor_compose::multichannel::dot_gain(ch.overlay_coverage(x), gain));
        } else {
            tint(sample(&ch.surface, r, factor), color, opacity, &|x| ch.overlay_coverage(x));
        }
    }
    // ⇧⌥-click mask view (#196): the layer mask tinted over the hidden areas in the Layer Mask
    // Display Options colour and opacity (red at 50 % unless set).
    if !solo_mask && let Some((m, MaskViewMode::Overlay)) = shown_mask {
        let [cr, cg, cb] = mask_rgb;
        tint(sample(m, r, factor), imagenor_color::Color::rgb(cr, cg, cb), mask_opacity, &|x| 1.0 - x);
    }
    Some(out.into_iter().map(|p| Color32::from_rgba_premultiplied(q(p[0]), q(p[1]), q(p[2]), q(p[3]))).collect())
}

/// `r` of a one-channel surface sampled every `factor` px, mapped to colours row by row (in
/// parallel off the web).
fn mask_px(s: &Surface, r: Rect, factor: u32, color: impl Fn(f32) -> Color32 + Sync) -> Vec<Color32> {
    let (w, h) = (r.width().div_ceil(factor) as usize, r.height().div_ceil(factor) as usize);
    let mut px = vec![Color32::TRANSPARENT; w * h];
    let row = |y: usize, out: &mut [Color32]| {
        let mut vals = vec![0.0f32; out.len()];
        s.sample_row_strided(r.y0 + (y as u32 * factor) as i32, r.x0, factor as i32, 0, &mut vals);
        for (o, v) in out.iter_mut().zip(vals) {
            *o = color(v);
        }
    };
    if w == 0 {
        return px;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        px.par_chunks_mut(w).enumerate().for_each(|(y, out)| row(y, out));
    }
    #[cfg(target_arch = "wasm32")]
    for (y, out) in px.chunks_mut(w).enumerate() {
        row(y, out);
    }
    px
}

/// A float in 0..=1 as an 8-bit channel value.
fn q(x: f32) -> u8 {
    (x.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn view_key(v: &ChannelView, look: Look) -> u64 {
    let s = serde_json::to_string(&(v, look.mask_rgb, look.mask_opacity)).unwrap_or_default();
    s.bytes().fold(look.in_color as u64 + 1, |h, b| h.wrapping_mul(1_099_511_628_211).wrapping_add(b as u64))
        ^ u64::from(imagenor_compose::multichannel::spot_dot_gain().to_bits()).rotate_left(31)
}

/// Make the channel-view texture of document `idx` current; `None` = nothing to draw.
pub fn ensure(app: &mut ImagenorApp, ctx: &egui::Context, idx: usize, display: Option<u32>) -> Option<egui::TextureId> {
    let st = app.session.documents().get(idx)?;
    let view = st.channel_view.clone();
    let active = st.active_layer;
    let (revision, last_damage) = (st.revision, st.last_damage);
    let content = revision.wrapping_sub(st.view_revision);
    let id = st.doc.id.0;
    if view.is_plain(&st.doc) {
        if let Some(c) = app.channel_views.get_mut(&id) {
            c.valid = false;
        }
        return None;
    }
    // Mask and channel views are drawn over the canvas: show the same live document,
    // otherwise an opaque grayscale mask hides the stroke until it is committed (#2078).
    // The plain-composite path above needs no preview work.
    let (doc, preview_key) = crate::canvas::filter_channel_preview(app, idx, ctx).unwrap_or_else(|| crate::canvas::display_doc(app, idx));
    // Interface ▸ Show Channels in Color tints single colour channel views on the canvas too,
    // not just the panel thumbnails (#2385). The view key carries the flag and the Layer Mask
    // Display Options, so changing them rebuilds the texture.
    let look = Look::of(&app.session);
    // Printed spot inks go through the display transform, so its key is part of the view's.
    let inks = prints_inks(&doc, &view);
    let screen_key = if inks { Screen::key(app, &doc, display) } else { 0 };
    let key = view_key(&view, look) ^ screen_key.rotate_left(17);
    // Never exceed what the GPU accepts (egui panics on oversized textures).
    let max_side = (ctx.input(|i| i.max_texture_side) as u32).clamp(256, MAX_SIDE);
    // All visible spot planes are sampled together for ordered overprinting. Bound their
    // combined float buffers to 32 MiB even in documents with many printing inks.
    let spot_count = if view.visible_colors(color_count(&doc)) > 0 {
        (0..doc.channels.len()).filter(|&i| view.alpha_shown(i) && imagenor_compose::multichannel::is_overprint_spot(&doc, i)).count()
    } else {
        0
    };
    let max_side = (8 * 1024 * 1024usize).checked_div(spot_count).map_or(max_side, |samples| max_side.min((samples.isqrt() as u32).max(1)));
    let factor = doc.size.width.max(doc.size.height).div_ceil(max_side).max(1);
    // A live preview can mutate the same Arc in place. Content revision and preview_key, not
    // pointer identity, determine whether these flattened pixels are still current.
    if let Some(c) = app.channel_views.get_mut(&id) {
        if let Some(s) = c.source.as_mut().filter(|s| s.factor == factor && s.content == content && s.preview_key == preview_key) {
            s.revision = revision;
        } else {
            c.source = None;
        }
    }
    if let Some(c) = app.channel_views.get(&id)
        && c.key == key
        && c.factor == factor
        && c.valid
        && c.revision == revision
        && c.preview_key == preview_key
    {
        return c.tex.as_ref().map(|t| t.id());
    }
    // The display transform itself is looked up only when the view is redrawn.
    let screen = if inks { Screen::of(app, &doc, display) } else { Screen::default() };
    let damage =
        app.channel_views.get(&id).and_then(|c| crate::canvas::damage_since(app, idx, (c.revision, c.preview_key), (revision, preview_key), 0, last_damage));
    if let Some(c) = app.channel_views.get_mut(&id)
        && c.key == key
        && c.factor == factor
        && c.valid
        && let Some(tex) = c.tex.as_mut()
        && let Some(d) = damage
    {
        // Re-render just the damage, snapped to the sampling grid so a downsampled texture
        // (big documents) updates in place too.
        let f = factor as i32;
        let d = d.intersect(&doc.bounds());
        let r = Rect::new(d.x0.div_euclid(f) * f, d.y0.div_euclid(f) * f, d.x1, d.y1).intersect(&doc.bounds());
        if !r.is_empty() {
            let size = [r.width().div_ceil(factor) as usize, r.height().div_ceil(factor) as usize];
            // Nothing to draw there (the ink erased) still clears what the texture showed.
            let px = render_with_source(&doc, &view, r, factor, look, active, CompositeSource { cached: None, fresh: &mut None, screen: &screen })
                .unwrap_or_else(|| vec![Color32::TRANSPARENT; size[0] * size[1]]);
            tex.set_partial([(r.x0 / f) as usize, (r.y0 / f) as usize], egui::ColorImage::new(size, px), TextureOptions::LINEAR);
        }
        let tex_id = tex.id();
        c.revision = revision;
        c.preview_key = preview_key;
        return Some(tex_id);
    }
    let b = doc.bounds();
    let cached = app.channel_views.get(&id).and_then(|c| c.source.as_ref()).map(|s| s.pixels.as_slice());
    let mut fresh = None;
    let px = render_with_source(&doc, &view, b, factor, look, active, CompositeSource { cached, fresh: &mut fresh, screen: &screen });
    let Some(px) = px else {
        // Nothing to draw (visible spot channels without ink): remembered, so the next frames
        // don't look again, and the texture is dropped.
        match app.channel_views.get_mut(&id) {
            Some(c) => {
                c.tex = None;
                c.revision = revision;
                c.preview_key = preview_key;
                c.key = key;
                c.factor = factor;
                c.valid = true;
            }
            None => {
                app.channel_views.insert(id, Cache { revision, key, preview_key, factor, valid: true, tex: None, source: None });
            }
        }
        return None;
    };
    let new_source = fresh.is_some();
    let size = [b.width().div_ceil(factor) as usize, b.height().div_ceil(factor) as usize];
    let img = egui::ColorImage::new(size, px);
    match app.channel_views.get_mut(&id) {
        Some(c) if c.tex.as_ref().is_some_and(|t| t.size() == size) => {
            if let Some(t) = c.tex.as_mut() {
                t.set(img, TextureOptions::LINEAR);
            }
            c.revision = revision;
            c.preview_key = preview_key;
            c.key = key;
            c.factor = factor;
            c.valid = true;
            if let Some(pixels) = fresh.take() {
                c.source = Some(SampledComposite { revision, content, preview_key, factor, pixels });
            }
        }
        _ => {
            let tex = ctx.load_texture(format!("channel-view-{id}"), img, TextureOptions::LINEAR);
            // A composite still current (checked above) is kept when none was rendered.
            let kept = app.channel_views.remove(&id).and_then(|c| c.source);
            let source = fresh.map(|pixels| SampledComposite { revision, content, preview_key, factor, pixels }).or(kept);
            app.channel_views.insert(id, Cache { revision, key, preview_key, factor, valid: true, tex: Some(tex), source });
        }
    }
    if new_source {
        for (other_id, c) in &mut app.channel_views {
            if *other_id != id {
                c.source = None;
            }
        }
    }
    app.channel_views.get(&id).and_then(|c| c.tex.as_ref()).map(|t| t.id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use imagenor_engine::Session;
    use imagenor_engine::channel_cmds::ChannelTarget;
    use serde_json::json;

    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 8, "height": 4})).unwrap();
        s
    }

    #[test]
    fn composite_bands_keep_the_downsample_grid() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 41, "height": 700})).unwrap();
        s.execute("edit.fill", json!({"color": "#398db2"})).unwrap();
        let doc = &s.active().unwrap().doc;
        let rect = doc.bounds();
        let full = imagenor_compose::render(doc, rect);
        let full_ref = &full;
        for factor in [1, 2, 3, 5] {
            let expected: Vec<_> = (0..rect.height())
                .step_by(factor as usize)
                .flat_map(|y| {
                    (0..rect.width()).step_by(factor as usize).map(move |x| {
                        let p = full_ref.get(rect.x0 + x as i32, rect.y0 + y as i32);
                        let a = p[3].clamp(0.0, 1.0);
                        [p[0] * a + 1.0 - a, p[1] * a + 1.0 - a, p[2] * a + 1.0 - a, 1.0]
                    })
                })
                .collect();
            assert_eq!(composite(doc, rect, factor), expected, "factor {factor}");
        }
    }

    #[test]
    fn channel_eyes_reuse_composite_until_pixels_change() {
        let mut app = ImagenorApp::new(Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 64, "height": 32})).unwrap();
        app.run("edit.fill", json!({"color": "#4080c0"})).unwrap();
        app.sync_views();
        let ctx = egui::Context::default();
        app.run("channel.setVisible", json!({"channel": "red", "visible": false})).unwrap();
        assert!(ensure(&mut app, &ctx, 0, None).is_some());
        let id = app.session.active().unwrap().doc.id.0;
        let first = app.channel_views.get_mut(&id).unwrap().source.as_mut().unwrap();
        let original_sample = first.pixels[0];
        // Mark the cache: a recomposite overwrites it, while a freed buffer's address can come back.
        first.pixels[0] = [0.0, 1.0, 0.0, 1.0];

        app.run("channel.setVisible", json!({"channel": "green", "visible": false})).unwrap();
        assert!(ensure(&mut app, &ctx, 0, None).is_some());
        let reused = app.channel_views.get(&id).unwrap().source.as_ref().unwrap();
        assert_eq!(reused.pixels[0], [0.0, 1.0, 0.0, 1.0], "visibility does not recompose the pixels");

        app.run("edit.fill", json!({"color": "#e02010"})).unwrap();
        assert!(ensure(&mut app, &ctx, 0, None).is_some());
        // A partial damage upload discards the source; a full redraw may replace it.
        // In either case, cached samples must never refer to the pre-edit pixels.
        if let Some(source) = app.channel_views.get(&id).unwrap().source.as_ref() {
            assert_ne!(source.pixels[0], original_sample, "a full redraw replaces stale pixels");
        }
        app.run("channel.setVisible", json!({"channel": "red", "visible": true})).unwrap();
        assert!(ensure(&mut app, &ctx, 0, None).is_some());
        let refreshed = app.channel_views.get(&id).unwrap().source.as_ref().unwrap();
        let st = app.session.active().unwrap();
        assert_eq!(refreshed.revision, st.revision);
        assert_ne!(refreshed.pixels[0], original_sample, "new pixels must be recomposited");
        let expected = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        let mut unused = None;
        let actual = render_with_source(
            &st.doc,
            &st.channel_view,
            st.doc.bounds(),
            1,
            Look::default(),
            st.active_layer,
            CompositeSource { cached: Some(&refreshed.pixels), fresh: &mut unused, screen: &Screen::default() },
        )
        .unwrap();
        assert_eq!(actual, expected, "reused pixels must preserve channel colours");
        assert!(unused.is_none(), "reuse must not create a second composite");
    }

    #[test]
    fn plain_composite_draws_nothing() {
        let s = session();
        let st = s.active().unwrap();
        assert!(render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).is_none());
    }

    #[test]
    fn spot_overlay_previews_with_the_spot_dot_gain() {
        // A 50 % tint of a black spot ink printed over the white composite: its coverage is the 50 %
        // dot plus Color Settings › Spot's dot gain (read, not changed: the setting is process-wide).
        let mut s = session();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        s.execute("channel.newSpot", json!({"name": "Ink", "color": "#000000", "solidity": 0})).unwrap();
        let st = s.active_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut st.doc);
        let ch = doc.channels.last_mut().unwrap();
        ch.surface.write_region(imagenor_geom::Rect::new(0, 0, 1, 1), &[0.5]);
        let i = doc.channels.len() - 1;
        st.channel_view.alpha_visible = vec![false; i + 1];
        st.channel_view.alpha_visible[i] = true;
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        let gain = imagenor_compose::multichannel::spot_dot_gain();
        let paper = 1.0 - imagenor_compose::multichannel::dot_gain(0.5, gain);
        assert!(px[0].a() == 255 && (f32::from(px[0].r()) / 255.0 - paper).abs() <= 1.5 / 255.0, "{:?} vs {paper} at {gain} %", px[0]);
    }

    #[test]
    fn quick_mask_overlay_is_red_over_masked_areas() {
        let mut s = session();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        assert_eq!(px[0], Color32::TRANSPARENT, "selected: no overlay");
        assert_eq!(px[6], Color32::from_rgba_premultiplied(128, 0, 0, 128), "masked: 50% red");
    }

    #[test]
    fn quick_mask_without_selection_shows_no_overlay_in_either_mode() {
        // #2743: nothing selected is a colourless mask, whichever way the colour reads.
        for (before, after) in [(None, Some("selected")), (Some("selected"), None), (Some("selected"), Some("masked"))] {
            let mut s = session();
            if let Some(i) = before {
                s.execute("channel.options", json!({"channel": "quickMask", "indicates": i})).unwrap();
            }
            s.execute("select.editInQuickMaskMode", json!({})).unwrap();
            let st = s.active().unwrap();
            let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
            assert!(px.iter().all(|p| *p == Color32::TRANSPARENT), "{before:?}");
            if let Some(i) = after {
                s.execute("channel.options", json!({"channel": "quickMask", "indicates": i})).unwrap();
                let st = s.active().unwrap();
                let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
                assert!(px.iter().all(|p| *p == Color32::TRANSPARENT), "{before:?} → {i}");
            }
        }
        // Selected Areas with Select All: the whole canvas is coloured.
        let mut s = session();
        s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
        s.execute("select.all", json!({})).unwrap();
        s.execute("select.editInQuickMaskMode", json!({})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        assert!(px.iter().all(|p| *p == Color32::from_rgba_premultiplied(128, 0, 0, 128)));
    }

    #[test]
    fn layer_mask_views_and_damage_on_the_downsampled_grid() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 37, "height": 21})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("paint.gradient", json!({"from": [0, 0], "to": [37, 0], "colors": ["#000000", "#ffffff"], "target": "mask"})).unwrap();
        s.execute("view.layerMask", json!({"mode": "gray"})).unwrap();
        let st = s.active().unwrap();
        let b = st.doc.bounds();
        let full = render(&st.doc, &st.channel_view, b, 1, Look::default(), st.active_layer).unwrap();
        assert!(full[0].r() < 10 && full[36].r() > 245 && full[0].a() == 255, "opaque grayscale ramp");
        // A sub-rect starting on the factor grid matches the same pixels of the full render.
        for f in [1u32, 2, 3] {
            let all = render(&st.doc, &st.channel_view, b, f, Look::default(), st.active_layer).unwrap();
            let w = b.width().div_ceil(f) as usize;
            let r = Rect::new(3 * f as i32, 2 * f as i32, 30, 19);
            let part = render(&st.doc, &st.channel_view, r, f, Look::default(), st.active_layer).unwrap();
            let pw = r.width().div_ceil(f) as usize;
            for (i, p) in part.iter().enumerate() {
                assert_eq!(*p, all[(i / pw + 2) * w + i % pw + 3], "factor {f}, pixel {i}");
            }
        }
        s.execute("view.layerMask", json!({"mode": "overlay"})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, b, 1, Look::default(), st.active_layer).unwrap();
        assert!(px[0].r() >= 124 && px[0].g() == 0 && px[0].a() >= 124, "about 50% red over the hidden end: {:?}", px[0]);
        assert!(px[36].a() <= 4, "next to nothing over the revealed end: {:?}", px[36]);
    }

    #[test]
    fn layer_mask_views_show_the_feathered_mask() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 37, "height": 21})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("paint.gradient", json!({"from": [0, 0], "to": [37, 0], "colors": ["#000000", "#ffffff"], "target": "mask"})).unwrap();
        s.execute("layer.layerMask.edit", json!({"feather": 4})).unwrap();
        s.execute("view.layerMask", json!({"mode": "gray"})).unwrap();

        let st = s.active().unwrap();
        let bounds = st.doc.bounds();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        let raw = layer.mask.as_ref().unwrap().surface.sample_channel(0, 0, 0);
        let effective = imagenor_compose::masks::combined_mask(layer, bounds).unwrap();
        let softened = effective.sample_channel(0, 0, 0);
        assert!((softened - raw).abs() > 0.01, "the fixture has a visible feather at its edge");

        let gray = render(&st.doc, &st.channel_view, bounds, 1, Look::default(), st.active_layer).unwrap();
        assert_eq!(gray[0], Color32::from_gray(q(softened)), "gray view uses the compositor's feathered mask");

        s.execute("view.layerMask", json!({"mode": "overlay"})).unwrap();
        let st = s.active().unwrap();
        let overlay = render(&st.doc, &st.channel_view, bounds, 1, Look::default(), st.active_layer).unwrap();
        let alpha = 0.5 * (1.0 - softened);
        let red = AlphaChannel::DEFAULT_COLOR.to_rgb();
        assert_eq!(overlay[0], Color32::from_rgba_premultiplied(q(red[0] * alpha), q(red[1] * alpha), q(red[2] * alpha), q(alpha)));
    }

    /// Layer Mask Display Options: the rubylith takes their colour and opacity, alone over the
    /// composite and with a colour channel hidden.
    #[test]
    fn layer_mask_overlay_takes_its_display_options() {
        let mut s = session();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"color": "#0000ff"})).unwrap();
        s.execute("layer.layerMask.hideAll", json!({})).unwrap();
        s.execute("view.layerMask", json!({"mode": "overlay"})).unwrap();
        let green = Look { mask_rgb: [0.0, 1.0, 0.0], mask_opacity: 0.25, ..Look::default() };
        let st = s.active().unwrap();
        let b = st.doc.bounds();
        assert_eq!(render(&st.doc, &st.channel_view, b, 1, Look::default(), st.active_layer).unwrap()[0], Color32::from_rgba_premultiplied(128, 0, 0, 128));
        assert_eq!(render(&st.doc, &st.channel_view, b, 1, green, st.active_layer).unwrap()[0], Color32::from_rgba_premultiplied(0, 64, 0, 64));
        // Red hidden: the white picture shows cyan, then green at 25 % over it.
        s.execute("channel.setVisible", json!({"channel": "red", "visible": false})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(render(&st.doc, &st.channel_view, b, 1, green, st.active_layer).unwrap()[0], Color32::from_rgb(0, 255, 191));
    }

    /// `cargo test --release -p imagenor-ui-egui --lib mask_view_switch_24mp -- --ignored --nocapture`
    #[test]
    #[ignore = "benchmark"]
    fn mask_view_switch_24mp() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 6000, "height": 4000})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("edit.fill", json!({"color": "#d0402b"})).unwrap();
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
        s.execute("paint.gradient", json!({"from": [0, 0], "to": [6000, 0], "colors": ["#000000", "#ffffff"], "target": "mask"})).unwrap();
        let factor = 6000u32.div_ceil(MAX_SIDE);
        for mode in ["gray", "overlay"] {
            s.execute("view.layerMask", json!({"mode": mode})).unwrap();
            let st = s.active().unwrap();
            let mut best = f64::MAX;
            for _ in 0..8 {
                let t = std::time::Instant::now();
                let px = render(&st.doc, &st.channel_view, st.doc.bounds(), factor, Look::default(), st.active_layer).unwrap();
                let img = egui::ColorImage::new([3000, 2000], px);
                std::hint::black_box(img);
                best = best.min(t.elapsed().as_secs_f64() * 1000.0);
            }
            println!("24 MP mask view {mode}: {best:.1} ms (render at 1/{factor})");
        }
    }

    /// Interface ▸ Show Channels in Color (#2385): a solo RGB / CMYK channel tints the canvas
    /// instead of staying gray, like the panel thumbnails wired in #1986.
    #[test]
    fn show_channels_in_color_tints_the_canvas() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": "rgb"})).unwrap();
        s.execute("edit.fill", json!({"color": "#4080c0"})).unwrap();
        s.execute("channel.target", json!({"channel": "green"})).unwrap();
        let st = s.active().unwrap();
        let b = st.doc.bounds();
        assert_eq!(render(&st.doc, &st.channel_view, b, 1, Look::default(), st.active_layer).unwrap()[0], Color32::from_gray(128));
        assert_eq!(
            render(&st.doc, &st.channel_view, b, 1, Look { in_color: true, ..Look::default() }, st.active_layer).unwrap()[0],
            Color32::from_rgb(0, 128, 0)
        );

        let mut s = Session::new();
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": "cmyk"})).unwrap();
        s.execute("edit.fill", json!({"color": "#4080c0"})).unwrap();
        s.execute("channel.target", json!({"channel": "cyan"})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look { in_color: true, ..Look::default() }, st.active_layer).unwrap()[0];
        assert!(px.r() < 100 && px.g() > 150 && px.b() > 150, "cyan ink, not gray: {px:?}");
        let gray = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap()[0];
        assert_eq!(gray.r(), gray.g(), "off stays grayscale");
    }

    /// Lab: a and b tint over a neutral Lightness; Lightness itself stays gray (Adobe's exception).
    #[test]
    fn show_channels_in_color_lab_lightness_stays_gray() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 4, "height": 4, "mode": "lab"})).unwrap();
        s.execute("edit.fill", json!({"color": "#4080c0"})).unwrap();
        let b = s.active().unwrap().doc.bounds();
        s.execute("channel.target", json!({"channel": {"color": 0}})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, b, 1, Look { in_color: true, ..Look::default() }, st.active_layer).unwrap()[0];
        let spread = px.r().max(px.g().max(px.b())) as i32 - px.r().min(px.g().min(px.b())) as i32;
        assert!(spread <= 3, "Lightness stays gray: {px:?}");
        s.execute("channel.target", json!({"channel": {"color": 1}})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, b, 1, Look { in_color: true, ..Look::default() }, st.active_layer).unwrap()[0];
        assert!(px.r() != px.g() || px.g() != px.b(), "a channel is tinted, not gray: {px:?}");
    }

    /// The canvas texture cache is keyed by the preference, so toggling it rebuilds the view.
    #[test]
    fn ensure_honours_show_channels_in_color() {
        let mut app = ImagenorApp::new(Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
        app.sync_views();
        app.run("channel.target", json!({"channel": "green"})).unwrap();
        let ctx = egui::Context::default();
        assert!(ensure(&mut app, &ctx, 0, None).is_some());
        let key_off = app.channel_views.values().next().unwrap().key;
        app.session.execute("prefs.set", json!({"values": {"interface.showChannelsInColor": true}})).unwrap();
        assert!(ensure(&mut app, &ctx, 0, None).is_some());
        let key_on = app.channel_views.values().next().unwrap().key;
        assert_ne!(key_off, key_on, "the preference changes the cached view key");
        // So do the Layer Mask Display Options.
        app.session.execute("channel.options", json!({"channel": "mask", "color": "#00ff00", "opacity": 70})).unwrap();
        assert!(ensure(&mut app, &ctx, 0, None).is_some());
        assert_ne!(app.channel_views.values().next().unwrap().key, key_on, "the overlay options change the cached view key");
    }

    #[test]
    fn solo_alpha_is_grayscale_and_colour_channels_split() {
        let mut s = session();
        s.execute("edit.fill", json!({"color": "#ff8000"})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 4})).unwrap();
        s.execute("channel.new", json!({"fill": "selection"})).unwrap();
        let st = s.active().unwrap();
        assert_eq!(st.channel_view.target, ChannelTarget::Alpha(0));
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        assert_eq!((px[0], px[5]), (Color32::WHITE, Color32::BLACK));
        // Green alone: grayscale of the green channel; with blue hidden only.
        s.execute("channel.target", json!({"channel": "green"})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        assert_eq!(px[0], Color32::from_gray(128));
        s.execute("channel.target", json!({"channel": "composite"})).unwrap();
        s.execute("channel.setVisible", json!({"channel": "red", "visible": false})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 2, Look::default(), st.active_layer).unwrap();
        assert_eq!(px.len(), 4 * 2);
        assert_eq!(px[0], Color32::from_rgb(0, 128, 0));
    }

    #[test]
    fn rgb_off_shows_alpha_quick_mask_or_the_layer_mask() {
        let mut s = session();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("channel.new", json!({"fill": "white"})).unwrap();
        s.execute("channel.setVisible", json!({"channel": "composite", "visible": true})).unwrap();
        s.execute("channel.setVisible", json!({"channel": "composite", "visible": false})).unwrap();
        let st = s.active().unwrap();
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        assert_eq!(px[0], Color32::WHITE, "Alpha alone is the channel, not the red image");

        let mut q = session();
        q.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        q.execute("select.editInQuickMaskMode", json!({})).unwrap();
        q.execute("channel.setVisible", json!({"channel": "composite", "visible": false})).unwrap();
        let st = q.active().unwrap();
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        assert_eq!(px[0], Color32::WHITE, "Quick Mask alone is grayscale, not the red composite");

        let mut m = session();
        m.execute("layer.new.layer", json!({})).unwrap();
        m.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        m.execute("layer.layerMask.hideAll", json!({})).unwrap();
        m.execute("channel.setVisible", json!({"channel": "composite", "visible": false})).unwrap();
        let st = m.active().unwrap();
        assert_eq!(st.channel_view.visible_colors(3), 0);
        let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).unwrap();
        assert_eq!(px[0], Color32::BLACK, "the hidden mask reads black, not the red layer");
    }

    // Independent RGB reference: the compositor's public rendering API, sampled over white.
    // `composite` deliberately retains native CMYK for the channel-view cache.
    fn printed_composite_reference(doc: &Document, area: Rect, factor: u32) -> Vec<[f32; 4]> {
        let buffer = imagenor_compose::render(doc, area);
        let mut result = Vec::new();
        for y in (area.y0..area.y1).step_by(factor as usize) {
            for x in (area.x0..area.x1).step_by(factor as usize) {
                let p = buffer.get(x, y);
                let alpha = p[3].clamp(0.0, 1.0);
                result.push([p[0] * alpha + 1.0 - alpha, p[1] * alpha + 1.0 - alpha, p[2] * alpha + 1.0 - alpha, 1.0]);
            }
        }
        result
    }

    /// A white-backed `mode`/`depth` document, 3×1, with a 0.8/0.4/0.2 picture and two overlapping
    /// spot inks (`a` covers 1, ½, 0 of the pixels; `b` the reverse).
    fn spot_doc(mode: ColorMode, depth: imagenor_color::SampleType, sa: f32, sb: f32) -> Document {
        use imagenor_color::{Color, PixelFormat};
        let mut doc = Document::with_background("spots", imagenor_geom::Size::new(3, 1), mode, depth, Color::rgb(0.8, 0.4, 0.2));
        let fmt = PixelFormat::new(ColorMode::Grayscale, depth, false);
        for (name, rgb, s, vals) in [("a", [0.0, 0.6, 0.65], sa, [1.0, 0.5, 0.0]), ("b", [0.9, 0.2, 0.5], sb, [0.0, 0.5, 1.0])] {
            let mut sf = Surface::new(fmt);
            sf.write_region(Rect::new(0, 0, 3, 1), &vals);
            doc.channels.push(AlphaChannel { spot: Some((Color::rgb(rgb[0], rgb[1], rgb[2]), s)), ..AlphaChannel::new(name, sf) });
        }
        doc
    }

    /// Visible spot channels of RGB and CMYK documents print over the composite as inks (#10249),
    /// the same as the compositor's overprint, in panel order; not as a tint.
    #[test]
    fn spot_eyes_overprint_the_composite() {
        for mode in [ColorMode::Rgb, ColorMode::Cmyk] {
            for depth in [imagenor_color::SampleType::U8, imagenor_color::SampleType::U16] {
                for (sa, sb) in [(0.0, 0.0), (0.5, 1.0), (1.0, 0.5)] {
                    for swapped in [false, true] {
                        let mut doc = spot_doc(mode, depth, sa, sb);
                        if swapped {
                            doc.channels.reverse();
                        }
                        let mut v = ChannelView::default();
                        v.set_alpha_visible(0, true);
                        v.set_alpha_visible(1, true);
                        let px = render(&doc, &v, doc.bounds(), 1, Look::default(), None).unwrap();
                        let mut want = imagenor_compose::Buffer { rect: doc.bounds(), px: printed_composite_reference(&doc, doc.bounds(), 1) };
                        imagenor_compose::multichannel::overprint(&mut want, &doc, |_| true);
                        for (x, (got, w)) in px.iter().zip(&want.px).enumerate() {
                            assert_eq!(got.a(), 255, "{mode:?} {depth:?}: opaque");
                            let w = [q(w[0]), q(w[1]), q(w[2])];
                            assert_eq!([got.r(), got.g(), got.b()], w, "{mode:?} {depth:?} s {sa}/{sb} swapped {swapped} x {x}");
                        }
                        // Only the visible ink prints; where it has none the canvas shows through.
                        v.set_alpha_visible(1, false);
                        let one = render(&doc, &v, doc.bounds(), 1, Look::default(), None).unwrap();
                        let mut want = imagenor_compose::Buffer { rect: doc.bounds(), px: printed_composite_reference(&doc, doc.bounds(), 1) };
                        imagenor_compose::multichannel::overprint(&mut want, &doc, |i| i == 0);
                        let (solid, bare) = if swapped { (2, 0) } else { (0, 2) };
                        let w = want.px[solid];
                        assert_eq!([one[solid].r(), one[solid].g(), one[solid].b()], [q(w[0]), q(w[1]), q(w[2])]);
                        assert_eq!(one[bare], Color32::TRANSPARENT);
                    }
                }
            }
        }
    }

    /// Only inked pixels replace the canvas: where every visible spot is 0 the overlay stays
    /// transparent, so the normal (colour-managed, full-resolution) canvas shows there, and an empty
    /// spot channel draws nothing and renders no composite at all.
    #[test]
    fn uninked_pixels_leave_the_canvas_alone() {
        for factor in [1, 2] {
            let mut doc = spot_doc(ColorMode::Rgb, imagenor_color::SampleType::U8, 1.0, 1.0);
            doc.size = imagenor_geom::Size::new(4, 2);
            let fmt = doc.channels[0].surface.format();
            let mut sparse = Surface::new(fmt);
            sparse.write_pixel(0, 0, &[1.0]);
            doc.channels[0].surface = sparse;
            doc.channels[1].surface = Surface::new(fmt);
            let mut v = ChannelView::default();
            v.set_alpha_visible(0, true);
            v.set_alpha_visible(1, true);
            let px = render(&doc, &v, doc.bounds(), factor, Look::default(), None).unwrap();
            assert_eq!(px[0], Color32::from_rgb(0, q(0.6), q(0.65)), "/{factor}: solid teal where the ink is");
            assert!(px[1..].iter().all(|p| *p == Color32::TRANSPARENT), "/{factor}: {px:?}");
            // Only the empty spot shown: nothing to print, and no composite rendered for it.
            v.set_alpha_visible(0, false);
            let mut fresh = None;
            let px = render_with_source(
                &doc,
                &v,
                doc.bounds(),
                factor,
                Look::default(),
                None,
                CompositeSource { cached: None, fresh: &mut fresh, screen: &Screen::default() },
            );
            assert!(px.is_none(), "/{factor}: an empty spot draws no texture");
            assert!(fresh.is_none(), "/{factor}: an empty spot needs no composite");
        }
    }

    /// A few inked pixels composite only their bounding box, not the whole document, and print the
    /// same as over the whole composite; ink everywhere renders the whole one, kept for the cache.
    #[test]
    fn sparse_inks_composite_only_their_bounding_box() {
        use imagenor_doc::{Layer, LayerContent};
        for factor in [1, 2, 3] {
            let mut doc = spot_doc(ColorMode::Rgb, imagenor_color::SampleType::U8, 0.5, 1.0);
            doc.size = imagenor_geom::Size::new(60, 40);
            let mut ramp = Surface::new(doc.pixel_format());
            for y in 0..40 {
                for x in 0..60 {
                    ramp.write_pixel(x, y, &[x as f32 / 59.0, y as f32 / 39.0, 0.5, 1.0]);
                }
            }
            doc.layers.push(Layer::new("ramp", LayerContent::Raster(ramp)));
            let fmt = doc.channels[0].surface.format();
            let mut sparse = Surface::new(fmt);
            sparse.write_pixel(12, 0, &[1.0]);
            sparse.write_pixel(18, 6, &[0.5]);
            doc.channels[0].surface = sparse;
            doc.channels[1].surface = Surface::new(fmt);
            let mut v = ChannelView::default();
            v.set_alpha_visible(0, true);
            v.set_alpha_visible(1, true);
            let b = doc.bounds();
            let mut fresh = None;
            let source = CompositeSource { cached: None, fresh: &mut fresh, screen: &Screen::default() };
            let got = render_with_source(&doc, &v, b, factor, Look::default(), None, source).unwrap();
            assert!(fresh.is_none(), "/{factor}: two inked pixels render no whole composite");
            let whole = composite_sampled(&doc, b, factor);
            let ink = imagenor_compose::multichannel::Ink::of(&doc, &doc.channels[0]);
            let w = 60usize.div_ceil(factor as usize);
            let f = factor as usize;
            let inked = [(12 / f, 0), (18 / f, 6 / f)];
            for (k, px) in got.iter().enumerate() {
                let Some(&(x, y)) = inked.iter().find(|&&(x, y)| y * w + x == k) else {
                    assert_eq!(*px, Color32::TRANSPARENT, "/{factor} px {k}");
                    continue;
                };
                let mut want = [whole[k]];
                let gain = imagenor_compose::multichannel::spot_dot_gain();
                ink.apply_with_gain(&mut want, [doc.channels[0].surface.pixel((x * f) as i32, (y * f) as i32)[0]], gain);
                let want = Color32::from_rgb(q(want[0][0]), q(want[0][1]), q(want[0][2]));
                assert_eq!(*px, want, "/{factor} ({x}, {y})");
            }
            // Ink everywhere: the bounding box is the whole document, rendered once for the cache.
            let mut solid = Surface::new(fmt);
            solid.fill_rect(b, &[1.0]);
            doc.channels[1].surface = solid;
            let mut fresh = None;
            let source = CompositeSource { cached: None, fresh: &mut fresh, screen: &Screen::default() };
            assert!(render_with_source(&doc, &v, b, factor, Look::default(), None, source).is_some());
            assert!(fresh.is_some(), "/{factor}: ink everywhere renders the whole composite");
        }
    }

    /// A visible spot channel without ink draws no texture over the canvas, and remembers that; a
    /// spot with ink shown later draws one.
    #[test]
    fn uninked_spot_draws_no_texture() {
        let mut app = ImagenorApp::new(Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
        // No selection: an empty spot channel, shown over the composite.
        app.run("channel.newSpot", json!({"color": "#00ffff", "solidity": 0})).unwrap();
        app.sync_views();
        let ctx = egui::Context::default();
        let id = app.session.active().unwrap().doc.id.0;
        let st = app.session.active().unwrap();
        assert!(prints_inks(&st.doc, &st.channel_view), "the composite and the spot are both shown");
        assert!(ensure(&mut app, &ctx, 0, None).is_none(), "no ink: nothing drawn");
        assert!(app.channel_views.get(&id).is_some_and(|c| c.tex.is_none() && c.valid), "and remembered");
        assert!(ensure(&mut app, &ctx, 0, None).is_none());
        // A second spot made from a selection has ink: the texture shows it.
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        app.run("channel.newSpot", json!({"color": "#ff00ff", "solidity": 0})).unwrap();
        assert!(ensure(&mut app, &ctx, 0, None).is_some(), "ink: drawn");
        assert!(app.channel_views.get(&id).is_some_and(|c| c.tex.is_some()));
    }

    /// Printed inks go through the canvas display transform (monitor profile, Proof Colors), as the
    /// canvas around them does.
    #[test]
    fn printed_inks_follow_the_display_transform() {
        use imagenor_cms::{Builtin, TransformOptions};
        let doc = spot_doc(ColorMode::Rgb, imagenor_color::SampleType::U8, 1.0, 1.0);
        let mut v = ChannelView::default();
        v.set_alpha_visible(0, true);
        let plain = render(&doc, &v, doc.bounds(), 1, Look::default(), None).unwrap();
        let t = imagenor_cms::transform::cached(Builtin::Srgb.profile(), Builtin::DisplayP3.profile(), TransformOptions::default()).unwrap();
        let screen = Screen { encode_srgb: false, transform: Some(t.clone()) };
        let shown =
            render_with_source(&doc, &v, doc.bounds(), 1, Look::default(), None, CompositeSource { cached: None, fresh: &mut None, screen: &screen }).unwrap();
        // x 0: solid teal; x 2: no ink of channel 0, so transparent either way.
        let mut teal = [0.0f32, 0.6, 0.65, 1.0];
        t.apply(&mut teal, 4);
        assert_ne!(plain[0], shown[0]);
        assert_eq!(shown[0], Color32::from_rgb(q(teal[0]), q(teal[1]), q(teal[2])));
        assert_eq!((plain[2], shown[2]), (Color32::TRANSPARENT, Color32::TRANSPARENT));
    }

    /// A linear (32-bit) document's composite is sRGB-encoded on its way to the screen. Its inks are
    /// sRGB colours converted into the linear profile, so a solid ink shows its stored colour, not a
    /// brightened one.
    #[test]
    fn printed_inks_keep_their_colour_in_a_linear_document() {
        let mut doc = spot_doc(ColorMode::Rgb, imagenor_color::SampleType::F32, 1.0, 1.0);
        doc.icc_profile = Some(imagenor_cms::Builtin::LinearSrgb.profile().to_bytes());
        let mut v = ChannelView::default();
        v.set_alpha_visible(0, true);
        let encoded = Screen { encode_srgb: true, transform: None };
        let shown =
            render_with_source(&doc, &v, doc.bounds(), 1, Look::default(), None, CompositeSource { cached: None, fresh: &mut None, screen: &encoded }).unwrap();
        let (got, want) = ([shown[0].r(), shown[0].g(), shown[0].b()], [0, q(0.6), q(0.65)]);
        assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1), "{got:?} vs the stored {want:?}");
    }

    /// Alpha channels and Quick Mask still tint, over the printed inks.
    #[test]
    fn alpha_tint_draws_over_the_inks() {
        let mut doc = spot_doc(ColorMode::Rgb, imagenor_color::SampleType::U8, 1.0, 1.0);
        let mut sel = Surface::new(imagenor_color::PixelFormat::new(ColorMode::Grayscale, imagenor_color::SampleType::U8, false));
        sel.write_region(Rect::new(0, 0, 3, 1), &[0.0, 0.0, 0.0]);
        doc.channels.push(AlphaChannel::new("Alpha 1", sel));
        let mut v = ChannelView::default();
        v.set_alpha_visible(0, true);
        v.set_alpha_visible(2, true);
        let px = render(&doc, &v, doc.bounds(), 1, Look::default(), None).unwrap();
        // Solid opaque teal at x 0, then the default red rubylith at 50 % over it.
        let teal = [0.0f32, 0.6, 0.65];
        let red = AlphaChannel::DEFAULT_COLOR.to_rgb();
        let want: Vec<u8> = (0..3).map(|j| q(red[j] * 0.5 + teal[j] * 0.5)).collect();
        assert_eq!(vec![px[0].r(), px[0].g(), px[0].b()], want);
    }

    /// Editing a spot (colour, solidity, visibility) or the picture under it refreshes the canvas texture.
    #[test]
    fn spot_edits_refresh_the_overlay() {
        let mut app = ImagenorApp::new(Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 16, "height": 8, "background": "white"})).unwrap();
        app.run("select.all", json!({})).unwrap();
        let spot = app.run("channel.newSpot", json!({"color": "#00ffff", "solidity": 0})).unwrap()["channel"].as_u64().unwrap();
        app.sync_views();
        let ctx = egui::Context::default();
        let id = app.session.active().unwrap().doc.id.0;
        let pixel = |app: &ImagenorApp| {
            let st = app.session.active().unwrap();
            render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).map(|px| px[0])
        };
        assert!(ensure(&mut app, &ctx, 0, None).is_some());
        assert_eq!(pixel(&app), Some(Color32::from_rgb(0, 255, 255)), "solid transparent cyan over white");
        let edits = [
            ("channel.options", json!({"channel": spot, "color": "#ff00ff"})),
            // A gray picture first: a solid ink over white looks the same at any solidity.
            ("edit.fill", json!({"color": "#808080"})),
            ("channel.options", json!({"channel": spot, "solidity": 100})),
            ("channel.setVisible", json!({"channel": spot, "visible": false})),
        ];
        let mut last = pixel(&app);
        for (cmd, params) in edits {
            app.run(cmd, params.clone()).unwrap();
            let shown = ensure(&mut app, &ctx, 0, None);
            let now = pixel(&app);
            assert_ne!(now, last, "{cmd} {params}");
            let revision = app.session.active().unwrap().revision;
            match shown {
                Some(_) => assert_eq!(app.channel_views.get(&id).unwrap().revision, revision, "{cmd} {params}"),
                None => assert!(now.is_none(), "a hidden spot leaves the plain composite"),
            }
            last = now;
        }
    }

    /// The first draw of a big document composites a proxy, not the full canvas (#10249): it must
    /// pick the same pixels the full-resolution composite gives, in RGB and CMYK at 8 and 16 bit,
    /// with the inks printed over it the same way.
    #[test]
    fn proxy_composite_matches_the_full_resolution_one() {
        use imagenor_color::{BlendMode, SampleType};
        use imagenor_doc::{Layer, LayerContent, LayerMask};
        for mode in [ColorMode::Rgb, ColorMode::Cmyk] {
            for depth in [SampleType::U8, SampleType::U16] {
                for factor in [2, 3, 4] {
                    let mut doc = spot_doc(mode, depth, 0.5, 1.0);
                    doc.size = imagenor_geom::Size::new(37, 23);
                    let mut s = Surface::new(doc.pixel_format());
                    for y in 0..23 {
                        for x in 0..37 {
                            let (fx, fy) = (x as f32 / 36.0, y as f32 / 22.0);
                            s.write_pixel(x, y, &[fx, fy, (fx * fy * 7.0).fract(), 0.3 + 0.7 * fy]);
                        }
                    }
                    let mut layer = Layer::new("pattern", LayerContent::Raster(s));
                    layer.blend = BlendMode::Multiply;
                    layer.opacity = 0.8;
                    let mut mask = LayerMask::reveal_all();
                    mask.surface.fill_rect(Rect::new(5, 3, 20, 15), &[0.25]);
                    layer.mask = Some(mask);
                    doc.layers.push(layer);
                    for ch in &mut doc.channels {
                        let mut sf = Surface::new(ch.surface.format());
                        for y in 0..23 {
                            for x in 0..37 {
                                sf.write_pixel(x, y, &[((x * 3 + y * 5) % 11) as f32 / 10.0]);
                            }
                        }
                        ch.surface = sf;
                    }
                    assert!(proxy_matches(&doc));
                    let b = doc.bounds();
                    let (proxy, full) = (composite(&doc, b, factor), composite_sampled(&doc, b, factor));
                    assert_eq!(proxy.len(), full.len());
                    for (i, (p, f)) in proxy.iter().zip(&full).enumerate() {
                        assert!(p.iter().zip(f).all(|(p, f)| (p - f).abs() < 1e-4), "{mode:?} {depth:?} /{factor} px {i}: {p:?} != {f:?}");
                    }
                    let mut v = ChannelView::default();
                    v.set_alpha_visible(0, true);
                    v.set_alpha_visible(1, true);
                    let got = render(&doc, &v, b, factor, Look::default(), None).unwrap();
                    let mut want = imagenor_compose::Buffer {
                        rect: Rect::new(0, 0, 37usize.div_ceil(factor as usize) as i32, 23usize.div_ceil(factor as usize) as i32),
                        px: printed_composite_reference(&doc, b, factor),
                    };
                    let mut small = doc.clone();
                    small.channels.iter_mut().for_each(|c| c.surface = imagenor_compose::proxy::downsample(&c.surface, factor));
                    imagenor_compose::multichannel::overprint(&mut want, &small, |_| true);
                    let sw = want.rect.width();
                    let inked = |i: usize| {
                        let (x, y) = ((i as u32 % sw) as i32, (i as u32 / sw) as i32);
                        small.channels.iter().any(|c| c.surface.pixel(x, y).first().is_some_and(|v| *v > 0.0))
                    };
                    for (i, (g, w)) in got.iter().zip(&want.px).enumerate() {
                        let w = if inked(i) { Color32::from_rgba_premultiplied(q(w[0]), q(w[1]), q(w[2]), 255) } else { Color32::TRANSPARENT };
                        assert!(g.to_array().iter().zip(w.to_array()).all(|(a, b)| a.abs_diff(b) <= 1), "{mode:?} {depth:?} /{factor} px {i}: {g:?} != {w:?}");
                    }
                }
            }
        }
    }

    /// Feathered masks blur by document pixels, which a proxy would not scale: those documents keep
    /// the full-resolution composite.
    #[test]
    fn feathered_masks_keep_the_full_resolution_composite() {
        use imagenor_doc::{Layer, LayerContent, LayerMask};
        let mut doc = spot_doc(ColorMode::Rgb, imagenor_color::SampleType::U8, 1.0, 1.0);
        assert!(proxy_matches(&doc));
        let mut mask = LayerMask::reveal_all();
        mask.feather = 4.0;
        let mut inner = Layer::new("inner", LayerContent::Raster(Surface::new(doc.pixel_format())));
        inner.mask = Some(mask);
        doc.layers.push(Layer::group("group", vec![inner]));
        assert!(!proxy_matches(&doc));
        // Hidden layers are not composited: a hidden group (or a hidden layer in it) doesn't count.
        let last = doc.layers.len() - 1;
        doc.layers[last].visible = false;
        assert!(proxy_matches(&doc));
        doc.layers[last].visible = true;
        if let LayerContent::Group(g) = &mut doc.layers[last].content {
            g.children[0].visible = false;
        }
        assert!(proxy_matches(&doc));
    }

    /// A pattern fill's tiles keep their size on a proxy, so it would sample other pattern pixels:
    /// such documents keep the full-resolution composite unless the fill's own cache is shrunk with
    /// the proxy.
    #[test]
    fn uncached_pattern_fills_keep_the_full_resolution_composite() {
        use imagenor_doc::{Fill, FillCache, Layer, LayerContent};
        let pattern = Fill::Pattern { name: "p".into(), scale: 1.0, id: "p".into(), angle: 0.0, link: true, phase: (0.0, 0.0) };
        let mut doc = spot_doc(ColorMode::Rgb, imagenor_color::SampleType::U8, 1.0, 1.0);
        doc.layers.push(Layer::group("group", vec![Layer::new("pattern", LayerContent::Fill(pattern.clone()))]));
        assert!(!proxy_matches(&doc));
        let mut stale = Layer::new("pattern", LayerContent::Fill(pattern.clone()));
        stale.fill_cache = Some(FillCache { fill: Fill::Solid(imagenor_color::Color::WHITE), surface: Surface::new(doc.pixel_format()) });
        doc.layers.pop();
        doc.layers.push(stale);
        assert!(!proxy_matches(&doc));
        let mut cached = Layer::new("pattern", LayerContent::Fill(pattern.clone()));
        cached.fill_cache = Some(FillCache { fill: pattern, surface: Surface::new(doc.pixel_format()) });
        doc.layers.pop();
        doc.layers.push(cached);
        assert!(proxy_matches(&doc));
    }

    /// Solo spot channel view is grayscale and updates with edits on an RGB or CMYK document with
    /// no layer mask.
    #[test]
    fn solo_spot_is_grayscale_and_edits_without_layer_mask() {
        for mode in [ColorMode::Rgb, ColorMode::Cmyk] {
            let mut app = ImagenorApp::new(Session::new(), crate::Services::default());
            let mode_str = if mode == ColorMode::Rgb { "rgb" } else { "cmyk" };
            app.run("file.new", json!({"width": 8, "height": 4, "mode": mode_str})).unwrap();
            // Plain document has a background layer and no layer mask.
            assert!(app.session.active().unwrap().doc.layers.iter().all(|l| l.mask.is_none()));
            app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
            let spot = app.run("channel.newSpot", json!({"color": "#ff0000", "solidity": 0})).unwrap()["channel"].as_u64().unwrap();
            app.sync_views();
            // Target the spot channel alone (Channels panel row click).
            app.run("channel.target", json!({"channel": spot})).unwrap();
            let st = app.session.active().unwrap();
            assert_eq!(st.channel_view.visible_colors(color_count(&st.doc)), 0);
            let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer)
                .expect("solo spot channel must render without a layer mask");
            // Selected half (x 0..4) has ink (1.0 -> white in grayscale tone), unselected half is black (0.0).
            assert_eq!(px[0], Color32::WHITE, "{mode:?}: inked half is white tone");
            assert_eq!(px[7], Color32::BLACK, "{mode:?}: uninked half is black tone");

            // Editing the targeted spot channel updates the solo preview.
            app.run("select.rect", json!({"x": 4, "y": 0, "width": 4, "height": 4})).unwrap();
            app.run("edit.fill", json!({"color": "#ffffff"})).unwrap();
            let st = app.session.active().unwrap();
            let px2 = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).expect("edited spot channel must render");
            assert_eq!(px2[7], Color32::WHITE, "{mode:?}: newly filled area is now white");
        }
    }

    #[test]
    fn solo_spot_wins_over_an_unrelated_layer_mask() {
        for mode in ["rgb", "cmyk"] {
            let mut app = ImagenorApp::new(Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 8, "height": 4, "mode": mode})).unwrap();
            app.run("layer.layerMask.revealAll", json!({})).unwrap();
            app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
            let spot = app.run("channel.newSpot", json!({"color": "#ff0000", "solidity": 0})).unwrap()["channel"].as_u64().unwrap();
            app.sync_views();
            app.run("channel.target", json!({"channel": spot})).unwrap();
            let st = app.session.active().unwrap();
            assert_eq!(st.channel_view.visible_colors(color_count(&st.doc)), 0);
            let px = render(&st.doc, &st.channel_view, st.doc.bounds(), 1, Look::default(), st.active_layer).expect("solo spot renders");
            // A revealed layer mask is all white; the spot has ink on the left half only.
            assert_eq!(px[0], Color32::WHITE, "{mode}: inked half");
            assert_eq!(px[7], Color32::BLACK, "{mode}: uninked half shows the spot, not the mask");
        }
    }
}

#[cfg(test)]
mod native_ink_backport_tests {
    use super::*;
    use imagenor_doc::{SampleType, Size};
    use imagenor_engine::Session;
    use serde_json::json;

    #[test]
    fn cmyk_channel_views_preserve_rich_black_inks_at_all_depths() {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut doc = Document::with_background("Rich black", Size::new(8, 4), ColorMode::Cmyk, depth, imagenor_color::Color::rgba(1.0, 1.0, 1.0, 1.0));
            let bounds = doc.bounds();
            doc.layers[0].surface_mut().unwrap().fill_rect(bounds, &[1.0, 1.0, 1.0, 0.0, 1.0]);
            let mut session = Session::new();
            session.add_document(doc, None);
            for (name, expected) in [("cyan", Color32::BLACK), ("magenta", Color32::BLACK), ("yellow", Color32::BLACK), ("black", Color32::WHITE)] {
                session.execute("channel.target", json!({"channel":name})).unwrap();
                let st = session.active().unwrap();
                for factor in [1, 2, 3] {
                    let px = render(&st.doc, &st.channel_view, st.doc.bounds(), factor, Look::default(), st.active_layer).unwrap();
                    assert!(px.iter().all(|p| *p == expected), "{depth:?} {name}: {px:?}");
                }
            }
        }
    }

    #[test]
    fn hidden_ink_view_uses_document_profile() {
        for profile in ["gracol-2013-crpc6", "swop-2013-c3-crpc5"] {
            let mut doc =
                Document::with_background("Profile", Size::new(4, 4), ColorMode::Cmyk, SampleType::U16, imagenor_color::Color::rgba(1.0, 1.0, 1.0, 1.0));
            let bounds = doc.bounds();
            doc.layers[0].surface_mut().unwrap().fill_rect(bounds, &[0.2, 0.6, 0.8, 0.1, 1.0]);
            let mut session = Session::new();
            session.add_document(doc, None);
            session.execute("edit.assignProfile", json!({"profile":profile})).unwrap();
            session.execute("channel.setVisible", json!({"channel":"black","visible":false})).unwrap();
            let st = session.active().unwrap();
            let mut ink = ink_samples(&st.doc, &[0], &[0])[0];
            ink[3] = 0.0;
            let space = imagenor_compose::cmyk_space(&st.doc);
            let rgb = imagenor_color::convert::with_cmyk_space(space.as_ref(), || imagenor_color::convert::cmyk_to_rgb(ink));
            let expected = Color32::from_rgb(q(rgb[0]), q(rgb[1]), q(rgb[2]));
            assert_eq!(render(&st.doc, &st.channel_view, bounds, 1, Look::default(), st.active_layer).unwrap()[0], expected);
        }
    }

    #[test]
    fn channel_thumbnails_upload_native_inks_and_reuse_cached_textures() {
        for side in [8, 4200] {
            let mut doc =
                Document::with_background("Thumbs", Size::new(side, side), ColorMode::Cmyk, SampleType::U8, imagenor_color::Color::rgba(1.0, 1.0, 1.0, 1.0));
            let bounds = doc.bounds();
            doc.layers[0].surface_mut().unwrap().fill_rect(bounds, &[1.0, 1.0, 1.0, 0.0, 1.0]);
            let mut session = Session::new();
            session.add_document(doc, None);
            let mut app = ImagenorApp::new(session, crate::Services::default());
            let ctx = egui::Context::default();
            let ids = app.channel_thumbs(&ctx);
            let mut delta = ctx.tex_manager().write().take_delta();
            for (index, expected) in [(1, Color32::BLACK), (2, Color32::BLACK), (3, Color32::BLACK), (4, Color32::WHITE)] {
                let egui::ImageData::Color(image) = &delta.set.get(&ids[index]).unwrap().last().unwrap().image;
                assert!(image.pixels.iter().all(|p| *p == expected), "side={side}, channel={index}");
            }
            delta.clear();
            assert_eq!(app.channel_thumbs(&ctx), ids);
            assert!(ctx.tex_manager().write().take_delta().set.is_empty());
        }
    }
    #[test]
    fn cmyk_thumbnail_samples_preserve_inks_and_paper_alpha() {
        let mut doc = Document::with_background("Inks", Size::new(8, 4), ColorMode::Cmyk, SampleType::U8, imagenor_color::Color::rgba(1.0, 1.0, 1.0, 1.0));
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 1.0, 1.0, 0.0, 1.0]);
        let samples = ink_samples(&doc, &[0, 2, 5, 7], &[0, 3]);
        assert_eq!(samples, [[1.0, 1.0, 1.0, 0.0], [1.0, 1.0, 1.0, 0.0], [0.0; 4], [0.0; 4]].repeat(2));
        assert!(ink_samples(&doc, &[], &[0]).is_empty());
        assert!(ink_samples(&doc, &[i32::MAX], &[0]).is_empty());
    }
}

#[cfg(test)]
mod priority_spot_benchmark {
    use super::*;

    #[test]
    #[ignore = "synthetic 24 MP spot-preview memory/timing check"]
    fn many_inks_on_a_24mp_document_use_bounded_sample_buffers() {
        use imagenor_color::{Color, PixelFormat, SampleType};
        use imagenor_doc::Size;
        use std::time::Instant;
        let mut document = Document::with_background("24 MP inks", Size::new(6000, 4000), ColorMode::Rgb, SampleType::U8, Color::WHITE);
        let mut plane = Surface::new(PixelFormat::GRAY8);
        plane.fill_rect(document.bounds(), &[0.1]);
        let value = plane.pixel(0, 0)[0];
        for i in 0..56 {
            document
                .channels
                .push(AlphaChannel { spot: Some((Color::rgb(0.0, 1.0, 1.0), 0.0)), ..AlphaChannel::new(format!("Original synthetic ink {i}"), plane.clone()) });
        }
        let mut session = imagenor_engine::Session::new();
        session.open_document(document, None);
        let mut app = ImagenorApp::new(session, crate::Services::default());
        let ctx = egui::Context::default();
        let start = Instant::now();
        let texture = ensure(&mut app, &ctx, 0, None).unwrap();
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        let cache = app.channel_views.values().next().unwrap();
        let samples = 6000usize.div_ceil(cache.factor as usize) * 4000usize.div_ceil(cache.factor as usize);
        let plane_bytes = samples * 56 * size_of::<f32>();
        assert!(plane_bytes <= 32 * 1024 * 1024, "sample buffers use {plane_bytes} bytes");
        let delta = ctx.tex_manager().write().take_delta();
        let egui::ImageData::Color(image) = &delta.set.get(&texture).unwrap()[0].image;
        let coverage = imagenor_compose::multichannel::dot_gain(value, imagenor_compose::multichannel::spot_dot_gain());
        let red = q((1.0 - coverage).powi(56));
        let pixel = image.pixels[0];
        assert!(pixel.r().abs_diff(red) <= 1 && pixel.g() == 255 && pixel.b() == 255);
        eprintln!(
            "24 MP / 56 visible inks: {elapsed:.3} ms; factor {}; {samples} samples per plane; {plane_bytes} sampled-plane bytes; first pixel {pixel:?}",
            cache.factor
        );
    }
}
