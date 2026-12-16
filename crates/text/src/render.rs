//! Rasterizes a [`TextLayout`] into a document-space [`Surface`] of any pixel format.

use imagenor_color::{Color, PixelFormat, SampleType};
use imagenor_doc::text::AntiAlias;
use imagenor_geom::{Affine, Rect};
use imagenor_raster::Surface;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::DrawSettings;
use skrifa::{GlyphId, MetadataProvider};
use std::sync::Arc;

use crate::color_glyphs::{Ink, Limits, NoPaint, OutlineBounds, Painter, Shape};
use crate::glyph_color_context::Context as ColorContext;
use crate::layout::{GlyphOrient, PlacedGlyph, TextLayout};
use crate::raster::{Bounds, Coverage, LineSink, Pen, Xform, rect_to};
use crate::svg_glyphs::{self, SvgGlyph};
use crate::warp::{Placement, Warp};

#[cfg(not(target_arch = "wasm32"))]
use rayon::prelude::*;

/// Faux-italic slant in degrees (Photoshop-like).
pub const FAUX_ITALIC_DEG: f32 = 12.0;
/// Faux-bold ring radius as a fraction of the font size (tuned so stem weight stays close to the old summed-coverage look).
pub const FAUX_BOLD_RADIUS: f32 = 0.036;
/// Largest raster we produce (pixels), as a guard against absurd sizes.
const MAX_PIXELS: u64 = 256 * 1024 * 1024;
/// Cumulative coverage-pixel work budget across all colour and faux-bold passes of one render.
const MAX_PASS_PIXELS: u64 = MAX_PIXELS * 4;
/// Peak working bytes one rasterization may keep live. [`MAX_PIXELS`] does not bound them: the
/// accumulator and the output surface are both `stride` deep, and a faux-bold pass keeps one more
/// coverage buffer live, so a CMYK bold render reserves several times what a plain grey one does
/// for the same pixels.
const MAX_RASTER_BYTES: u64 = if cfg!(target_pointer_width = "64") { 4 << 30 } else { 1 << 30 };

/// Whether a `w` x `h` render's peak working bytes fit `max_bytes`: the f32 accumulator and the
/// output surface (both `stride` deep), plus the coverage buffers live at the peak. A plain pass
/// peaks inside `Coverage::finish`, which holds its accumulator and the vector it builds beside
/// it; a faux-bold pass peaks one buffer higher, since the resolved plain coverage is kept while
/// the bold pass resolves into it. `false` when the arithmetic overflows, so an absurd size is
/// refused rather than wrapping.
fn fits_raster_budget(w: usize, h: usize, stride: usize, sample: SampleType, bold: bool, max_bytes: u64) -> bool {
    let f32s = size_of::<f32>() as u64;
    let peak = (w as u64).checked_mul(h as u64).and_then(|px| {
        let deep = px.checked_mul(stride as u64)?.checked_mul(f32s + sample.bytes() as u64)?;
        let coverage = px.checked_mul(if bold { 3 } else { 2 })?.checked_mul(f32s)?;
        deep.checked_add(coverage)
    });
    peak.is_some_and(|b| b <= max_bytes)
}

/// A zeroed buffer, or `None` when its bytes cannot be reserved.
fn zeroed(len: usize) -> Option<Vec<f32>> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).ok()?;
    v.resize(len, 0.0);
    Some(v)
}

/// What a refused or unrenderable layout returns.
fn nothing(format: PixelFormat) -> Rendered {
    Rendered { surface: Surface::new(format), rect: Rect::new(0, 0, 0, 0) }
}

/// Maps raw area-coverage to the opacity Photoshop's anti-alias modes imply. Exponents above 1 thin
/// the fringe (sharper); below 1 widen it (stronger smoothing).
pub(crate) fn shape_antialias_coverage(cv: f32, mode: AntiAlias) -> f32 {
    if !cv.is_finite() {
        return 0.0;
    }
    let cv = cv.clamp(0.0, 1.0);
    match mode {
        AntiAlias::None => {
            if cv >= 0.5 {
                1.0
            } else {
                0.0
            }
        }
        AntiAlias::Smooth => cv,
        AntiAlias::Strong => cv.powf(0.55),
        AntiAlias::Crisp => cv.powf(1.35),
        AntiAlias::Sharp | AntiAlias::Windows | AntiAlias::WindowsLcd => cv.powf(2.2),
    }
}

/// Rendered text: pixels in document space plus the covered rectangle.
pub struct Rendered {
    pub surface: Surface,
    pub rect: Rect,
}

/// Bends text-space lines with a [`Warp`], then maps them through `post` into `inner`.
struct WarpSink<'a, S: LineSink> {
    inner: &'a mut S,
    warp: &'a Warp,
    post: Xform,
}

impl<S: LineSink> LineSink for WarpSink<'_, S> {
    fn line(&mut self, p0: (f64, f64), p1: (f64, f64)) {
        let len = ((p1.0 - p0.0).powi(2) + (p1.1 - p0.1).powi(2)).sqrt();
        let n = ((len / self.warp.max_segment()).ceil() as usize).clamp(1, 256);
        let map = |t: f64| {
            let (x, y) = self.warp.apply(p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t);
            self.post.apply(x, y)
        };
        let mut a = map(0.0);
        for i in 1..=n {
            let b = map(i as f64 / n as f64);
            self.inner.line(a, b);
            a = b;
        }
    }
}

/// Draws every glyph and decoration of `layout` whose style colour is `color` (or all of them
/// when `color` is `None`) into `sink`, through `transform` (text space → sink space), bending
/// the outlines with `warp` first (in text space).
fn draw(layout: &TextLayout, transform: &Xform, sink: &mut impl LineSink, only_color: Option<&Color>, warp: Option<&Warp>) {
    draw_pass(layout, transform, sink, only_color, warp, Pass::All);
}

/// Which part of the layout [`draw_pass`] emits. Faux bold draws each glyph at several offsets;
/// summing those into one coverage buffer saturates the antialiased edge pixels (hard, pixelated
/// stems), so the rasteriser draws every offset into its own buffer and merges them with `max`.
#[derive(Clone, Copy, PartialEq)]
enum Pass {
    /// Everything, all offsets (bounds, outlines).
    All,
    /// Non-bold glyphs and decorations.
    Plain,
    /// Bold glyphs at one offset (index into [`BOLD_OFFSETS`]).
    Bold(usize),
}

const BOLD_OFFSETS: [(f64, f64); 8] = [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (0.7, 0.7), (-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7)];

fn is_bold(layout: &TextLayout, g: &PlacedGlyph) -> bool {
    let face_bold = layout.faces.get(g.face as usize).is_some_and(|f| f.embolden);
    layout.styles.get(g.style as usize).is_some_and(|s| s.faux_bold) || face_bold
}

fn glyph_is_placed(layout: &TextLayout, g: &PlacedGlyph, warp: Option<&Warp>) -> bool {
    let Some(face) = layout.faces.get(g.face as usize) else {
        return false;
    };
    let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else {
        return false;
    };
    let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
    // A colour glyph paints its layers or its SVG document, so it counts even when its base glyph
    // has no outline.
    let id = GlyphId::new(g.id);
    if font.outline_glyphs().get(id).is_none() && color_glyph(&font, id, &coords).is_none() && !svg_glyphs::has(&font, id) {
        return false;
    }
    if let Some(w) = warp
        && matches!(w.place_glyph(glyph_center(layout, g, &font, face.size_px, &coords)), Placement::Hidden)
    {
        return false;
    }
    true
}

/// Distinct visible colours (`alpha > 0.0`) used by placed glyphs or decorations, each paired with
/// whether any placed glyph of that colour uses faux/synthetic bold.
fn visible_color_passes(layout: &TextLayout, warp: Option<&Warp>) -> Vec<(Color, bool)> {
    let mut colors: Vec<(Color, bool)> = Vec::new();
    let mut record = |c: Color, bold: bool| {
        if !(c.alpha.is_finite() && c.alpha > 0.0) {
            return;
        }
        match colors.iter_mut().find(|(existing, _)| *existing == c) {
            Some((_, b)) => *b |= bold,
            None => colors.push((c, bold)),
        }
    };
    for g in &layout.glyphs {
        let Some(st) = layout.styles.get(g.style as usize) else {
            continue;
        };
        if !(st.color.alpha.is_finite() && st.color.alpha > 0.0) {
            continue;
        }
        if glyph_is_placed(layout, g, warp) {
            record(st.color, is_bold(layout, g));
        }
    }
    for d in &layout.decorations {
        let Some(st) = layout.styles.get(d.style as usize) else {
            continue;
        };
        record(st.color, false);
    }
    colors
}

fn draw_pass(layout: &TextLayout, transform: &Xform, sink: &mut impl LineSink, only_color: Option<&Color>, warp: Option<&Warp>, pass: Pass) {
    for g in &layout.glyphs {
        let st = &layout.styles[g.style as usize];
        if only_color.is_some_and(|c| c != &st.color) {
            continue;
        }
        let face = &layout.faces[g.face as usize];
        let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else {
            continue;
        };
        let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        // Colour glyphs paint in their own colours ([`paint_color_glyphs`]); only their extent
        // counts here.
        // Smoothed or crisp, a glyph's edges stay in its bounds.
        if let Some(svg) = svg_glyph(&font, GlyphId::new(g.id), &coords, &st.color, false)
            && let Some((glyph, None)) = place(layout, g, &font, face.size_px, &coords, warp)
        {
            if only_color.is_none()
                && let Some([x0, y0, x1, y1]) = svg.bounds()
            {
                rect_to(sink, &transform.mul(&svg_units(&font, face.size_px, &coords, glyph)), x0, y0, x1, y1);
            }
            continue;
        }
        if let Some(color) = color_glyph(&font, GlyphId::new(g.id), &coords) {
            if only_color.is_none()
                && let Some((glyph, bend)) = place(layout, g, &font, face.size_px, &coords, warp)
            {
                let unit = font_units(&font, face.size_px, &coords, glyph);
                let outline = |shape: Shape, m: &Xform, s: &mut Bounds| shape_into(&font, &coords, shape, unit.mul(m), transform, bend, s);
                let mut b = Bounds::default();
                let _ = color.paint(LocationRef::new(&coords), &mut OutlineBounds::new(&mut b, outline));
                if let Some([x0, y0, x1, y1]) = b.rect {
                    rect_to(sink, &Xform::IDENTITY, x0, y0, x1, y1);
                }
            }
            continue;
        }
        let Some(outline) = font.outline_glyphs().get(GlyphId::new(g.id)) else {
            continue;
        };
        let mut glyph = glyph_xform(layout, g, face.skew_deg);
        // Type on a path moves each glyph rigidly: turned to the curve at its centre.
        let mut bend = warp;
        if let Some(w) = warp {
            match w.place_glyph(glyph_center(layout, g, &font, face.size_px, &coords)) {
                Placement::Bend => {}
                Placement::Hidden => continue,
                Placement::Frame(m) => {
                    glyph = Xform(m).mul(&glyph);
                    bend = None;
                }
            }
        }
        let bold = st.faux_bold || face.embolden;
        let r = (face.size_px * FAUX_BOLD_RADIUS) as f64;
        let single = [(0.0, 0.0)];
        let offsets: &[(f64, f64)] = match (pass, bold) {
            (Pass::Plain, true) => continue,
            (Pass::Bold(_), false) => continue,
            (Pass::Bold(k), true) => match BOLD_OFFSETS.get(k..=k) {
                Some(o) => o,
                None => continue,
            },
            (Pass::All, true) => &BOLD_OFFSETS,
            (_, false) => &single,
        };
        for &(ox, oy) in offsets {
            let local = glyph.mul(&Xform([1.0, 0.0, 0.0, 1.0, ox * r, oy * r]));
            let settings = DrawSettings::unhinted(Size::new(face.size_px), LocationRef::new(&coords));
            match bend {
                Some(w) => {
                    let mut ws = WarpSink { inner: &mut *sink, warp: w, post: *transform };
                    let mut pen = Pen::new(&mut ws, local);
                    if outline.draw(settings, &mut pen).is_ok() {
                        skrifa::outline::OutlinePen::close(&mut pen);
                    }
                }
                None => {
                    let mut pen = Pen::new(&mut *sink, transform.mul(&local));
                    if outline.draw(settings, &mut pen).is_ok() {
                        skrifa::outline::OutlinePen::close(&mut pen);
                    }
                }
            }
        }
    }
    if matches!(pass, Pass::Bold(_)) {
        return;
    }
    for d in &layout.decorations {
        let st = &layout.styles[d.style as usize];
        if only_color.is_some_and(|c| c != &st.color) {
            continue;
        }
        match warp {
            Some(w) => {
                let mut ws = WarpSink { inner: &mut *sink, warp: w, post: *transform };
                rect_to(&mut ws, &Xform::IDENTITY, d.x0 as f64, d.y0 as f64, d.x1 as f64, d.y1 as f64);
            }
            None => rect_to(sink, transform, d.x0 as f64, d.y0 as f64, d.x1 as f64, d.y1 as f64),
        }
    }
}

/// Font units (scaled to px, y up) → text space for a placed glyph: scales, faux italic,
/// Where a placed glyph goes: its outline map (px-scaled font units, y up → text space) and the
/// warp still to bend it with. `None` when type on a path hides it.
fn place<'w>(
    layout: &TextLayout,
    g: &PlacedGlyph,
    font: &skrifa::FontRef,
    size_px: f32,
    coords: &[NormalizedCoord],
    warp: Option<&'w Warp>,
) -> Option<(Xform, Option<&'w Warp>)> {
    let face_skew = layout.faces.get(g.face as usize).map_or(0.0, |f| f.skew_deg);
    let glyph = glyph_xform(layout, g, face_skew);
    // Type on a path moves each glyph rigidly: turned to the curve at its centre.
    match warp.map(|w| w.place_glyph(glyph_center(layout, g, font, size_px, coords))) {
        None | Some(Placement::Bend) => Some((glyph, warp)),
        Some(Placement::Hidden) => None,
        Some(Placement::Frame(m)) => Some((Xform(m).mul(&glyph), None)),
    }
}

/// `glyph` (see [`place`]) for unscaled font units, as colour glyphs paint in.
fn font_units(font: &skrifa::FontRef, size_px: f32, coords: &[NormalizedCoord], glyph: Xform) -> Xform {
    let upem = font.metrics(Size::unscaled(), LocationRef::new(coords)).units_per_em;
    let k = if upem > 0 { f64::from(size_px) / f64::from(upem) } else { 0.0 };
    glyph.mul(&Xform([k, 0.0, 0.0, k, 0.0, 0.0]))
}

/// `glyph` (see [`place`]) for SVG glyph units: font units with y pointing down.
fn svg_units(font: &skrifa::FontRef, size_px: f32, coords: &[NormalizedCoord], glyph: Xform) -> Xform {
    font_units(font, size_px, coords, glyph).mul(&Xform([1.0, 0.0, 0.0, -1.0, 0.0, 0.0]))
}

/// Draws `outline` through `local` (font space → text space), bent by `bend`, then mapped by
/// `transform` into `sink`.
fn draw_outline(
    outline: &skrifa::outline::OutlineGlyph,
    settings: DrawSettings,
    local: Xform,
    transform: &Xform,
    bend: Option<&Warp>,
    sink: &mut impl LineSink,
) {
    match bend {
        Some(w) => {
            let mut ws = WarpSink { inner: sink, warp: w, post: *transform };
            let mut pen = Pen::new(&mut ws, local);
            if outline.draw(settings, &mut pen).is_ok() {
                skrifa::outline::OutlinePen::close(&mut pen);
            }
        }
        None => {
            let mut pen = Pen::new(sink, transform.mul(&local));
            if outline.draw(settings, &mut pen).is_ok() {
                skrifa::outline::OutlinePen::close(&mut pen);
            }
        }
    }
}

/// The colour glyph `id` paints as, when the font has one and skrifa can walk its paint graph.
/// A graph it cannot walk (too deep, a cycle, a broken offset) leaves the glyph to its plain
/// outline in the text colour instead of dropping it.
fn color_glyph<'a>(font: &skrifa::FontRef<'a>, id: GlyphId, coords: &[NormalizedCoord]) -> Option<skrifa::color::ColorGlyph<'a>> {
    let color = font.color_glyphs().get(id)?;
    color.paint(LocationRef::new(coords), &mut NoPaint).is_ok().then_some(color)
}

/// The SVG glyph `id` paints as, when the font's SVG table has one that parses, its
/// `context-fill` in the text colour, its edges `crisp` or smoothed. Bent (warped) text leaves the glyph to its COLR or plain
/// outline, which bend with the type; type on a path and every other transform draw it.
fn svg_glyph(font: &skrifa::FontRef, id: GlyphId, coords: &[NormalizedCoord], color: &Color, crisp: bool) -> Option<Arc<SvgGlyph>> {
    svg_glyph_rgb(font, id, coords, color.to_rgb(), crisp)
}
fn svg_glyph_rgb(font: &skrifa::FontRef, id: GlyphId, coords: &[NormalizedCoord], rgb: [f32; 3], crisp: bool) -> Option<Arc<SvgGlyph>> {
    if !svg_glyphs::has(font, id) {
        return None;
    }
    let upem = font.metrics(Size::unscaled(), LocationRef::new(coords)).units_per_em;
    svg_glyphs::load(font, id, upem, rgb, crisp)
}

/// A colour glyph's clip [`Shape`], unscaled font units through `local` (font units → text
/// space), into `sink`: a glyph's outline, or a clip box, bent by `bend` like the outlines so it
/// still crops what it was meant to.
fn shape_into(
    font: &skrifa::FontRef,
    coords: &[NormalizedCoord],
    shape: Shape,
    local: Xform,
    transform: &Xform,
    bend: Option<&Warp>,
    sink: &mut impl LineSink,
) {
    match shape {
        Shape::Glyph(id) => {
            if let Some(outline) = font.outline_glyphs().get(id) {
                draw_outline(&outline, DrawSettings::unhinted(Size::unscaled(), LocationRef::new(coords)), local, transform, bend, sink);
            }
        }
        Shape::Box(b) => {
            let (x0, y0, x1, y1) = (f64::from(b.x_min), f64::from(b.y_min), f64::from(b.x_max), f64::from(b.y_max));
            match bend {
                Some(w) => rect_to(&mut WarpSink { inner: sink, warp: w, post: *transform }, &local, x0, y0, x1, y1),
                None => rect_to(sink, &transform.mul(&local), x0, y0, x1, y1),
            }
        }
    }
}

/// The premultiplied text accumulator colour glyphs composite into: `w` pixels wide, `format`'s
/// colour channels then alpha, with the rows anything was drawn in.
struct Canvas<'a> {
    acc: &'a mut [f32],
    w: usize,
    format: &'a PixelFormat,
    context: &'a ColorContext,
}

impl Canvas<'_> {
    /// Composites `px`, a `ww`-wide window of premultiplied sRGB at `(x0, y0)`, over the text
    /// in the document's colour model, times the text colour's opacity. `quantum` is the step of
    /// the window's channels (0 for float windows).
    fn put(&mut self, (x0, y0, ww): (usize, usize, usize), px: impl IntoIterator<Item = [f32; 4]>, color: &Color, quantum: f32) {
        let format = self.format;
        let n = format.mode.color_channels();
        let stride = n + 1;
        let opacity = color.alpha.clamp(0.0, 1.0);
        // Float documents keep extended (HDR, signed) colours, as the plain passes do.
        let keep_range = |v: f32| if format.sample == SampleType::F32 && v.is_finite() { v } else { v.clamp(0.0, 1.0) };
        let (native_color, [r, gr, bl]) = self.context.foreground(color);
        // Pixels in the text colour alone keep its own components, as plain glyphs do (a CMYK
        // black stays K only instead of coming back from sRGB as a four-colour black).
        let native = Some(native_color);
        for (i, s) in px.into_iter().enumerate() {
            let a = s[3] * opacity;
            let o = ((y0 + i / ww) * self.w + x0 + i % ww) * stride;
            let (true, Some(px)) = (a > 0.0, self.acc.get_mut(o..o + stride)) else { continue };
            let straight = [s[0] / s[3], s[1] / s[3], s[2] / s[3]];
            let rgb = straight.map(keep_range);
            // A quantised window holds the text colour rounded to its step, then premultiplied
            // and rounded again: half a step each, the second divided by the alpha.
            let tolerance = 1e-5 + quantum / s[3];
            let comps = match &native {
                None => rgb.to_vec(),
                Some(c) if straight.iter().zip([r, gr, bl]).all(|(v, f)| (v - f).abs() < tolerance) => c.iter().copied().map(keep_range).collect(),
                Some(_) => self.context.native(rgb),
            };
            let keep = 1.0 - a;
            for (p, c) in px.iter_mut().zip(&comps).take(n) {
                *p = c * a + *p * keep;
            }
            px[n] = a + px[n] * keep;
        }
    }
}

/// The pixel window `[x0, y0, x1, y1]` (a pixel of margin around a glyph's bounds) clamped to a
/// `w × h` raster, `None` when nothing of it is inside.
fn window([x0, y0, x1, y1]: [f64; 4], w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let clamp = |v: f64, hi: usize| v.clamp(0.0, hi as f64) as usize;
    let (wx0, wy0, wx1, wy1) = (clamp(x0.floor() - 1.0, w), clamp(y0.floor() - 1.0, h), clamp(x1.ceil() + 1.0, w), clamp(y1.ceil() + 1.0, h));
    (wx1 > wx0 && wy1 > wy0).then_some((wx0, wy0, wx1, wy1))
}

/// Paints the colour glyphs of `layout` in their own colours over the premultiplied accumulator
/// (`w × h`, `format`'s colour channels then alpha): their palette's or SVG document's sRGB
/// converted to the document's colour model, times the text colour's opacity. `None` when a
/// glyph's buffers could not be reserved or `limits` ran out (see [`Limits`]).
#[allow(clippy::too_many_arguments)]
fn paint_color_glyphs(
    layout: &TextLayout,
    xf: &Xform,
    warp: Option<&Warp>,
    format: &PixelFormat,
    antialias: AntiAlias,
    acc: &mut [f32],
    (w, h): (usize, usize),
    mut limits: Limits,
    context: &ColorContext,
) -> Option<()> {
    let mut canvas = Canvas { acc, w, format, context };
    for g in &layout.glyphs {
        let (Some(st), Some(face)) = (layout.styles.get(g.style as usize), layout.faces.get(g.face as usize)) else { continue };
        // A glyph the text colour's opacity hides paints nothing; walking it would only spend the
        // budget the visible text needs (as the plain passes skip it, `visible_color_passes`).
        let opacity = st.color.alpha.clamp(0.0, 1.0);
        if opacity.is_nan() || opacity <= 0.0 {
            continue;
        }
        let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else { continue };
        let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        let id = GlyphId::new(g.id);
        // Without anti-aliasing the renderer draws hard edges; the artwork's own opacity stays.
        let svg = svg_glyph_rgb(&font, id, &coords, context.foreground(&st.color).1, antialias == AntiAlias::None);
        let color = color_glyph(&font, id, &coords);
        if svg.is_none() && color.is_none() {
            continue;
        }
        let Some((glyph, bend)) = place(layout, g, &font, face.size_px, &coords, warp) else { continue };
        if let (Some(svg), None) = (&svg, bend) {
            let m = xf.mul(&svg_units(&font, face.size_px, &coords, glyph));
            let Some([x0, y0, x1, y1]) = svg.bounds() else { continue };
            let corners = [m.apply(x0, y0), m.apply(x1, y0), m.apply(x1, y1), m.apply(x0, y1)];
            let fold = |f: fn(f64, f64) -> f64, init: f64, y: bool| corners.iter().map(|p| if y { p.1 } else { p.0 }).fold(init, f);
            let rect = [
                fold(f64::min, f64::INFINITY, false),
                fold(f64::min, f64::INFINITY, true),
                fold(f64::max, f64::NEG_INFINITY, false),
                fold(f64::max, f64::NEG_INFINITY, true),
            ];
            let Some((wx0, wy0, wx1, wy1)) = window(rect, w, h) else { continue };
            let (ww, wh) = (wx1 - wx0, wy1 - wy0);
            let to_window = Xform([1.0, 0.0, 0.0, 1.0, -(wx0 as f64), -(wy0 as f64)]).mul(&m);
            // Drawing the window and compositing it into the text are two passes over it.
            limits.work = limits.work.checked_sub((ww as u64).checked_mul(wh as u64)?.checked_mul(2)?)?;
            // A document the renderer refuses (too costly filters, too many layers) draws nothing.
            let Some(pixmap) = svg.render(&to_window, u32::try_from(ww).ok()?, u32::try_from(wh).ok()?, limits.bytes, limits.work) else { continue };
            // The pixmap's alpha is the artwork's opacity times its edge coverage, which cannot be
            // told apart, so the anti-aliasing curves that reshape outline coverage leave it as is.
            let px = pixmap.pixels().iter().map(|p| [p.red(), p.green(), p.blue(), p.alpha()].map(|v| f32::from(v) / 255.0));
            canvas.put((wx0, wy0, ww), px, &st.color, 1.0 / 255.0);
            continue;
        }
        let Some(color) = color else { continue };
        let unit = font_units(&font, face.size_px, &coords, glyph);
        // The window the glyph can paint: its fills within their clips.
        let mut b = Bounds::default();
        let outline = |shape: Shape, m: &Xform, s: &mut Bounds| shape_into(&font, &coords, shape, unit.mul(m), xf, bend, s);
        if color.paint(LocationRef::new(&coords), &mut OutlineBounds::new(&mut b, outline)).is_err() {
            continue;
        }
        let Some(rect) = b.rect else { continue };
        let Some((wx0, wy0, wx1, wy1)) = window(rect, w, h) else { continue };
        let (ww, wh) = (wx1 - wx0, wy1 - wy0);
        let to_window = Xform([1.0, 0.0, 0.0, 1.0, -(wx0 as f64), -(wy0 as f64)]).mul(xf);
        let palettes = font.color_palettes();
        let palette = palettes.get(0);
        let [r, gr, bl] = context.foreground(&st.color).1;
        let outline = |shape: Shape, m: &Xform, s: &mut Coverage| shape_into(&font, &coords, shape, unit.mul(m), &to_window, bend, s);
        let ink = Ink { palette: palette.as_ref().map_or(&[][..], |p| p.colors()), foreground: [r, gr, bl, 1.0] };
        let mut painter = Painter::new(ww, wh, outline, to_window.mul(&unit), ink, antialias, limits);
        if color.paint(LocationRef::new(&coords), &mut painter).is_err() {
            continue;
        }
        // Compositing the window into the text is one more pass over it.
        limits.work = painter.work_left().checked_sub((ww as u64).checked_mul(wh as u64)?)?;
        canvas.put((wx0, wy0, ww), painter.finish()?, &st.color, 0.0);
    }
    Some(())
}

/// baseline shift, and the vertical-type orientation.
fn glyph_xform(layout: &TextLayout, g: &PlacedGlyph, face_skew_deg: f32) -> Xform {
    let Some(st) = layout.styles.get(g.style as usize) else {
        return Xform([1.0, 0.0, 0.0, -1.0, g.x as f64, g.y as f64]);
    };
    let hs = if st.horizontal_scale > 0.0 { st.horizontal_scale } else { 1.0 } as f64;
    let vs = if st.vertical_scale > 0.0 { st.vertical_scale } else { 1.0 } as f64;
    let skew_deg = if st.faux_italic { FAUX_ITALIC_DEG } else { 0.0 } + face_skew_deg;
    let skew = (skew_deg as f64).to_radians().tan() * vs;
    let shift = (st.baseline_shift_pt * layout.px_per_pt) as f64;
    let (x, y) = (g.x as f64, g.y as f64);
    match g.orient {
        GlyphOrient::Horizontal => Xform([hs, 0.0, skew, -vs, x, y - shift]),
        // Baseline shift moves upright glyphs in vertical type to the right.
        GlyphOrient::Upright => Xform([hs, 0.0, skew, -vs, x + shift, y]),
        // 90° clockwise: the glyph's up direction (and its baseline shift) points right.
        GlyphOrient::Rotated => Xform([0.0, 1.0, -1.0, 0.0, x, y]).mul(&Xform([hs, 0.0, skew, -vs, 0.0, -shift])),
    }
}

/// The horizontal centre (text space) of a placed glyph: the pen position plus half its advance.
fn glyph_center(layout: &TextLayout, g: &PlacedGlyph, font: &skrifa::FontRef, size_px: f32, coords: &[NormalizedCoord]) -> f64 {
    let hs = layout.styles.get(g.style as usize).map_or(1.0, |st| if st.horizontal_scale > 0.0 { st.horizontal_scale } else { 1.0 });
    let advance = match g.orient {
        GlyphOrient::Horizontal => font.glyph_metrics(Size::new(size_px), LocationRef::new(coords)).advance_width(GlyphId::new(g.id)).unwrap_or(0.0),
        _ => 0.0,
    };
    f64::from(g.x) + f64::from(advance * hs) / 2.0
}

/// The deformation of a type layer: the path it runs along, or its Warp Text settings (None
/// when neither applies).
pub fn layout_deform(layout: &TextLayout, layer: &imagenor_doc::TextLayer) -> Option<Warp> {
    Warp::on_path(&layer.shape).or_else(|| layout_warp(layout, layer.warp.as_ref()))
}

/// The warp to apply to `layout` (None when `warp` is absent, `warpNone` or flat).
pub fn layout_warp(layout: &TextLayout, warp: Option<&imagenor_doc::text::TextWarp>) -> Option<Warp> {
    Warp::new(warp?, layout.bounds()?)
}

/// Document-space bounds of the drawn text (integer pixel rectangle).
pub fn ink_rect(layout: &TextLayout, transform: &Affine) -> Rect {
    ink_rect_warped(layout, transform, None)
}

fn rect_from_bounds([x0, y0, x1, y1]: [f64; 4]) -> Rect {
    if ![x0, y0, x1, y1].into_iter().all(f64::is_finite) {
        return Rect::EMPTY;
    }

    let min = f64::from(i32::MIN);
    let max = f64::from(i32::MAX);
    let (x0, y0, x1, y1) =
        ((x0.floor() - 1.0).clamp(min, max), (y0.floor() - 1.0).clamp(min, max), (x1.ceil() + 1.0).clamp(min, max), (y1.ceil() + 1.0).clamp(min, max));
    if x1 <= x0 || y1 <= y0 || x1 - x0 > MAX_PIXELS as f64 || y1 - y0 > MAX_PIXELS as f64 {
        return Rect::EMPTY;
    }

    Rect::new(x0 as i32, y0 as i32, x1 as i32, y1 as i32)
}

/// Text-space bounds of the drawn glyph outlines and decorations, unrounded (`[x0, y0, x1, y1]`),
/// or `None` when nothing is drawn.
pub fn ink_bounds(layout: &TextLayout) -> Option<[f64; 4]> {
    let mut b = Bounds::default();
    draw(layout, &Xform::IDENTITY, &mut b, None, None);
    b.rect
}

/// [`ink_rect`] of warped text.
pub fn ink_rect_warped(layout: &TextLayout, transform: &Affine, warp: Option<&Warp>) -> Rect {
    let mut b = Bounds::default();
    draw(layout, &Xform(transform.m), &mut b, None, warp);
    b.rect.map(rect_from_bounds).unwrap_or(Rect::EMPTY)
}

/// Rasterizes `layout` through `transform` (text space → document pixels). The result always
/// has an alpha channel; colour is written in `format`'s colour model and sample depth.
pub fn rasterize(layout: &TextLayout, transform: &Affine, format: PixelFormat, antialias: AntiAlias) -> Rendered {
    rasterize_warped(layout, transform, format, antialias, None)
}

/// [`rasterize`] with the glyph outlines bent by `warp` (Type › Warp Text).
pub fn rasterize_warped(layout: &TextLayout, transform: &Affine, format: PixelFormat, antialias: AntiAlias, warp: Option<&Warp>) -> Rendered {
    rasterize_passes(layout, transform, format, antialias, warp, true)
}

/// [`rasterize_warped`] with every colour's coverage either confined to that colour's own ink
/// (`per_colour`) or spanning the whole text, the oracle the tests compare it with (#8602).
pub(crate) fn rasterize_passes(
    layout: &TextLayout,
    transform: &Affine,
    format: PixelFormat,
    antialias: AntiAlias,
    warp: Option<&Warp>,
    per_colour: bool,
) -> Rendered {
    rasterize_with_context(layout, transform, format, antialias, warp, per_colour, &ColorContext::legacy(format))
}
/// Rasterize with the destination document's ICC profile, retaining native foreground inks.
pub fn rasterize_managed(
    layout: &TextLayout,
    transform: &Affine,
    format: PixelFormat,
    antialias: AntiAlias,
    warp: Option<&Warp>,
    icc: Option<&[u8]>,
) -> Rendered {
    let colors = ColorContext::new(format, icc);
    rasterize_with_context(layout, transform, format, antialias, warp, true, &colors)
}
#[allow(clippy::too_many_arguments)]
fn rasterize_with_context(
    layout: &TextLayout,
    transform: &Affine,
    format: PixelFormat,
    antialias: AntiAlias,
    warp: Option<&Warp>,
    per_colour: bool,
    context: &ColorContext,
) -> Rendered {
    let format = PixelFormat { alpha: true, ..format };
    let rect = ink_rect_warped(layout, transform, warp);
    let (w, h) = (rect.width() as usize, rect.height() as usize);
    let mut surface = Surface::new(format);
    if w == 0 || h == 0 || (w as u64) * (h as u64) > MAX_PIXELS {
        return Rendered { surface, rect: Rect::new(0, 0, 0, 0) };
    }
    let colors = visible_color_passes(layout, warp);
    if colors.is_empty() {
        return Rendered { surface, rect: Rect::new(0, 0, 0, 0) };
    }
    let n = format.mode.color_channels();
    let stride = n + 1;
    let any_bold = colors.iter().any(|&(_, b)| b);
    if !fits_raster_budget(w, h, stride, format.sample, any_bold, MAX_RASTER_BYTES) {
        return nothing(format);
    }
    // Premultiplied accumulation.
    let Some(mut acc) = zeroed(w * h * stride) else {
        return nothing(format);
    };
    let xf = Xform([1.0, 0.0, 0.0, 1.0, -rect.x0 as f64, -rect.y0 as f64]).mul(&Xform(transform.m));
    let whole = Rect::new(0, 0, w as i32, h as i32);
    let mut pass_pixels = 0u64;
    for &(c, color_bold) in &colors {
        // Rasterise each colour only over its own glyphs (every offset of faux bold included):
        // a full-size pass per colour made text with many coloured runs cost colours x area
        // (#8602). Outside its ink a colour's coverage is zero, so the result is the same.
        let sub = if per_colour {
            let mut b = Bounds::default();
            draw_pass(layout, &xf, &mut b, Some(&c), warp, Pass::All);
            b.rect.map(rect_from_bounds).unwrap_or(Rect::EMPTY).intersect(&whole)
        } else {
            whole
        };
        if sub.is_empty() {
            continue;
        }
        let (sw, sh) = (sub.width() as usize, sub.height() as usize);
        let passes = 1 + if color_bold { BOLD_OFFSETS.len() } else { 0 };
        let Some(cost) = (sw as u64).checked_mul(sh as u64).and_then(|px| px.checked_mul(passes as u64)) else {
            return nothing(format);
        };
        let Some(total) = pass_pixels.checked_add(cost).filter(|&t| t <= MAX_PASS_PIXELS) else {
            return nothing(format);
        };
        pass_pixels = total;
        let xf = Xform([1.0, 0.0, 0.0, 1.0, -sub.x0 as f64, -sub.y0 as f64]).mul(&xf);
        let Some(mut cov) = Coverage::try_new(sw, sh) else {
            return nothing(format);
        };
        draw_pass(layout, &xf, &mut cov, Some(&c), warp, Pass::Plain);
        let Some(mut cov) = cov.finish() else {
            return nothing(format);
        };
        if color_bold {
            for k in 0..BOLD_OFFSETS.len() {
                let Some(mut bc) = Coverage::try_new(sw, sh) else {
                    return nothing(format);
                };
                draw_pass(layout, &xf, &mut bc, Some(&c), warp, Pass::Bold(k));
                let Some(bold_cov) = bc.finish() else {
                    return nothing(format);
                };
                for (a, b) in cov.iter_mut().zip(bold_cov) {
                    *a = a.max(b);
                }
            }
        }
        let comps = context.foreground(&c).0;
        let a = c.alpha.clamp(0.0, 1.0);
        composite(&mut acc, w, sub, &cov, stride, &comps, a, antialias);
    }
    // Colour glyphs get what the plain passes left of both budgets: the bytes beside the
    // accumulator and the output surface ([`fits_raster_budget`]), and the pixel work.
    let deep = (w as u64).saturating_mul(h as u64).saturating_mul(stride as u64).saturating_mul(size_of::<f32>() as u64 + format.sample.bytes() as u64);
    let limits = Limits { bytes: MAX_RASTER_BYTES.saturating_sub(deep), work: MAX_PASS_PIXELS.saturating_sub(pass_pixels) };
    if paint_color_glyphs(layout, &xf, warp, &format, antialias, &mut acc, (w, h), limits, context).is_none() {
        return nothing(format);
    }
    // Unpremultiply.
    unpremultiply(&mut acc, n, stride, format.sample);
    surface.write_region_par(rect, &acc);
    surface.prune();
    Rendered { surface, rect }
}

/// Composites one colour's coverage, covering `sub` of a `width`-pixel-wide premultiplied
/// accumulator, after [`shape_antialias_coverage`]. A pixel's maths reads and writes only its own
/// slots, so the rows are done in any order — one per thread — for exactly the same bytes.
#[allow(clippy::too_many_arguments)]
fn composite(acc: &mut [f32], width: usize, sub: Rect, cov: &[f32], stride: usize, comps: &[f32], a: f32, antialias: AntiAlias) {
    let n = comps.len();
    let (x0, x1) = (sub.x0.max(0) as usize * stride, sub.x1.max(0) as usize * stride);
    let (y0, sw, sh) = (sub.y0.max(0) as usize, sub.width() as usize, sub.height() as usize);
    if sw == 0 || sh == 0 {
        return;
    }
    let row = |acc: &mut [f32], cov: &[f32]| {
        let Some(acc) = acc.get_mut(x0..x1) else {
            return;
        };
        for (cv, px) in cov.iter().zip(acc.chunks_exact_mut(stride)) {
            let cv = shape_antialias_coverage(*cv, antialias);
            let s = cv * a;
            if s <= 0.0 {
                continue;
            }
            let keep = 1.0 - s;
            for j in 0..n {
                px[j] = comps[j] * s + px[j] * keep;
            }
            px[n] = s + px[n] * keep;
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    acc.par_chunks_mut(width * stride).skip(y0).take(sh).zip(cov.par_chunks(sw)).for_each(|(a, c)| row(a, c));
    #[cfg(target_arch = "wasm32")]
    acc.chunks_mut(width * stride).skip(y0).take(sh).zip(cov.chunks(sw)).for_each(|(a, c)| row(a, c));
}

/// Divides the premultiplied accumulator back to straight colour. Each pixel stands alone.
fn unpremultiply(acc: &mut [f32], n: usize, stride: usize, sample: SampleType) {
    let one = |px: &mut [f32]| {
        let a = px[n];
        if a > 0.0 {
            for v in &mut px[..n] {
                let straight = *v / a;
                // Float text can carry HDR and signed colours. Keep integer output bounded
                // and retain the old handling of non-finite intermediate values.
                *v = if sample == SampleType::F32 && straight.is_finite() { straight } else { straight.clamp(0.0, 1.0) };
            }
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    acc.par_chunks_exact_mut(stride).for_each(one);
    #[cfg(target_arch = "wasm32")]
    acc.chunks_exact_mut(stride).for_each(one);
}

/// One element of a glyph outline in document space (see [`outlines`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEl {
    MoveTo([f64; 2]),
    LineTo([f64; 2]),
    QuadTo([f64; 2], [f64; 2]),
    CurveTo([f64; 2], [f64; 2], [f64; 2]),
    Close,
}

/// Records outline commands through a text→document map (and an optional warp).
struct Recorder<'a> {
    glyph: Xform,
    post: Xform,
    warp: Option<&'a Warp>,
    out: Vec<PathEl>,
}

impl Recorder<'_> {
    fn map(&self, x: f32, y: f32) -> [f64; 2] {
        let (tx, ty) = self.glyph.apply(f64::from(x), f64::from(y));
        let (tx, ty) = match self.warp {
            Some(w) => w.apply(tx, ty),
            None => (tx, ty),
        };
        let (dx, dy) = self.post.apply(tx, ty);
        [dx, dy]
    }
}

impl skrifa::outline::OutlinePen for Recorder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.out.push(PathEl::MoveTo(p));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.map(x, y);
        self.out.push(PathEl::LineTo(p));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let (c, p) = (self.map(cx0, cy0), self.map(x, y));
        self.out.push(PathEl::QuadTo(c, p));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (a, b, p) = (self.map(cx0, cy0), self.map(cx1, cy1), self.map(x, y));
        self.out.push(PathEl::CurveTo(a, b, p));
    }
    fn close(&mut self) {
        self.out.push(PathEl::Close);
    }
}

/// Glyph outlines of `layout` in document space (through `transform`, bent by `warp`), one
/// element list per glyph, for Type › Create Work Path and Convert to Shape. Faux bold is not
/// applied (Photoshop also converts the regular outline); faux italic and scaling are. Under a
/// warp, control points are mapped directly, which is exact for straight segments and a close
/// approximation for curves.
pub fn outlines(layout: &TextLayout, transform: &Affine, warp: Option<&Warp>) -> Vec<Vec<PathEl>> {
    let mut glyphs = Vec::new();
    for g in &layout.glyphs {
        let face = &layout.faces[g.face as usize];
        let Ok(font) = skrifa::FontRef::from_index(face.font.data.as_ref(), face.font.index) else {
            continue;
        };
        let Some(outline) = font.outline_glyphs().get(GlyphId::new(g.id)) else {
            continue;
        };
        let coords: Vec<NormalizedCoord> = face.coords.iter().map(|&c| NormalizedCoord::from_bits(c)).collect();
        let mut glyph = glyph_xform(layout, g, face.skew_deg);
        let mut bend = warp;
        if let Some(w) = warp {
            match w.place_glyph(glyph_center(layout, g, &font, face.size_px, &coords)) {
                Placement::Bend => {}
                Placement::Hidden => continue,
                Placement::Frame(m) => {
                    glyph = Xform(m).mul(&glyph);
                    bend = None;
                }
            }
        }
        let mut rec = Recorder { glyph, post: Xform(transform.m), warp: bend, out: Vec::new() };
        let settings = DrawSettings::unhinted(Size::new(face.size_px), LocationRef::new(&coords));
        if outline.draw(settings, &mut rec).is_ok() && !rec.out.is_empty() {
            glyphs.push(rec.out);
        }
    }
    glyphs
}

#[cfg(test)]
mod tests {
    use super::{MAX_PIXELS, fits_raster_budget, rect_from_bounds, zeroed};
    use imagenor_color::SampleType;
    use imagenor_geom::Rect;

    #[test]
    fn bounds_are_clipped_without_overflow_and_oversized_rectangles_rejected() {
        let min = f64::from(i32::MIN);
        let max = f64::from(i32::MAX);
        let cases = [
            ([min, 0.0, min + 8.0, 8.0], Rect::new(i32::MIN, -1, i32::MIN + 9, 9)),
            ([max - 8.0, 0.0, max, 8.0], Rect::new(i32::MAX - 9, -1, i32::MAX, 9)),
            ([-f64::MAX, 0.0, f64::MAX, 8.0], Rect::EMPTY),
            ([0.0, 0.0, MAX_PIXELS as f64, 8.0], Rect::EMPTY),
            ([0.25, -3.25, 10.1, 8.8], Rect::new(-1, -5, 12, 10)),
        ];

        for (bounds, expected) in cases {
            let first = rect_from_bounds(bounds);
            assert_eq!(first, expected, "bounds: {bounds:?}");
            assert_eq!(rect_from_bounds(bounds), first, "bounds: {bounds:?}");
        }
    }

    /// #4979: the pixel cap says nothing about bytes, so the peak is admitted from the channel
    /// depth of the accumulator and surface, the sample size and the faux-bold coverage buffers.
    /// A 100 x 100 grey+alpha render at 8-bit keeps 2 x (4 + 1) + 2 x 4 = 18 bytes a pixel live.
    #[test]
    fn the_byte_budget_follows_channels_depth_and_faux_bold() {
        let px = 100 * 100;
        assert!(fits_raster_budget(100, 100, 2, SampleType::U8, false, px * 18));
        assert!(!fits_raster_budget(100, 100, 2, SampleType::U8, false, px * 18 - 1), "the allowance is exact");

        // The same pixels cost more with more channels, a wider sample, or a bold pass.
        assert!(!fits_raster_budget(100, 100, 5, SampleType::U8, false, px * 18), "CMYK is deeper");
        assert!(!fits_raster_budget(100, 100, 2, SampleType::F32, false, px * 18), "f32 output is wider");
        assert!(!fits_raster_budget(100, 100, 2, SampleType::U8, true, px * 18), "bold holds one more buffer");
        assert!(fits_raster_budget(100, 100, 2, SampleType::U8, true, px * 22), "2 x 5 + 3 x 4 bytes a pixel");

        // A size whose peak overflows is refused rather than wrapping to a small number.
        assert!(!fits_raster_budget(usize::MAX, usize::MAX, 5, SampleType::F32, true, u64::MAX));
        // Nothing is reserved for a buffer that cannot be served.
        assert!(zeroed(usize::MAX).is_none());
    }
}
