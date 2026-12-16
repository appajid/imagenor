//! Colour transforms between profiles through the PCS, with rendering intents, black point
//! compensation, soft-proofing chains, and fast lookup-table evaluation of pixel buffers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::curve::Curve;
use crate::math;
use crate::pipeline::{Pipeline, Stage};
use crate::profile::{ColorSpace, Pcs, Profile, ProfileClass};
use crate::{CmsError, GpuMatrixShaper, Intent};

/// Sample storage of a byte buffer for [`Transform::convert_bytes_many`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleKind {
    U8,
    U16,
    F32,
}

/// Options for building a [`Transform`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TransformOptions {
    pub intent: Intent,
    /// Adobe-style black point compensation (ignored for absolute colorimetric).
    pub bpc: bool,
    /// `true`: float buffers go through the exact pipeline (default). `false`: float buffers use
    /// the same lookup tables as integer buffers (faster, for previews).
    pub precise_float: bool,
}

impl Default for TransformOptions {
    fn default() -> Self {
        Self { intent: Intent::RelativeColorimetric, bpc: true, precise_float: true }
    }
}

/// Legacy sampling dimensions retained for clients constructing their own preview LUTs.
pub const GRID_3D: usize = 33;
pub const GRID_4D: usize = 17;
const TABLE_1D: usize = GpuMatrixShaper::INPUT_INTERVALS;
/// Resolution of output shaper tables (indexed by `x^(1/4)`).
const OUT_TABLE: usize = GpuMatrixShaper::OUTPUT_ENTRIES;

/// Accelerated representation of a transform.
#[derive(Debug)]
enum Core {
    /// Input curves (sampled per input channel over `[0, 1]`, 4096+1 entries; 256 exact
    /// entries for 8-bit input) followed by an optional matrix.
    Shaper {
        curves8: Vec<[f32; 256]>,
        curves: Vec<Vec<f32>>,
        matrix: Option<(usize, usize, Vec<f32>, Vec<f32>)>,
    },
    /// Original profile stages, avoiding a second lossy device-link resampling.
    Lut(Pipeline),
    RgbLut(Box<crate::rgb_lut::RgbLut>),
    /// No acceleration possible: use the exact pipeline.
    Exact,
}

/// Output inverse-curve tables indexed by `x^(1/4)` (accurate near black even for pure gamma
/// curves, whose slope is infinite at zero).
#[derive(Debug)]
struct Post {
    tables: Vec<Vec<f32>>,
}

impl Post {
    #[inline]
    fn eval(&self, c: usize, x: f32) -> f32 {
        let t = &self.tables[c];
        let u = x.clamp(0.0, 1.0).sqrt().sqrt() * (OUT_TABLE - 1) as f32;
        let i = (u as usize).min(OUT_TABLE - 2);
        let f = u - i as f32;
        t[i] + (t[i + 1] - t[i]) * f
    }
}

/// A colour transform from one profile's device space to another's.
///
/// Build once (it precomputes lookup tables) and apply to any number of buffers from any
/// thread. Buffers are interleaved; colour channels come first in each pixel and any further
/// channels (alpha, spot) are copied or left alone.
#[derive(Debug)]
pub struct Transform {
    inputs: usize,
    outputs: usize,
    opts: TransformOptions,
    pipeline: Pipeline,
    core: Core,
    post: Option<Post>,
    /// Exact device-white override for integer and fast-display paths.
    white_fix: Option<(Vec<f32>, Vec<f32>)>,
}

impl Transform {
    /// Transform from `src` to `dst` with `intent`, optionally with black point compensation.
    pub fn new(src: &Profile, dst: &Profile, intent: Intent, bpc: bool) -> Result<Transform, CmsError> {
        Self::with_options(src, dst, TransformOptions { intent, bpc, ..Default::default() })
    }

    pub fn with_options(src: &Profile, dst: &Profile, opts: TransformOptions) -> Result<Transform, CmsError> {
        let stages = link_stages(src, dst, opts.intent, opts.bpc)?;
        let mut t = Self::from_pipeline(Pipeline::new(src.channels(), stages), opts);
        if opts.intent != Intent::AbsoluteColorimetric {
            t.fix_white(src.color_space, dst.color_space);
        }
        Ok(t)
    }

    /// Soft-proof transform `src → proof → dst` (Photoshop View › Proof Setup): `intent`/`bpc`
    /// apply to the document → proof step; the proof → display step is relative colorimetric
    /// with BPC, or absolute colorimetric without BPC when `simulate_paper` is set (paper
    /// colour and black ink simulated).
    pub fn proof(src: &Profile, proof: &Profile, dst: &Profile, intent: Intent, bpc: bool, simulate_paper: bool) -> Result<Transform, CmsError> {
        let mut stages = link_stages(src, proof, intent, bpc)?;
        stages.push(Stage::Clamp01);
        let (i2, b2) = if simulate_paper { (Intent::AbsoluteColorimetric, false) } else { (Intent::RelativeColorimetric, true) };
        stages.extend(link_stages(proof, dst, i2, b2)?);
        Ok(Self::from_pipeline(Pipeline::new(src.channels(), stages), TransformOptions { intent, bpc, precise_float: true }))
    }

    /// Builds a transform from an arbitrary pipeline over normalised values.
    pub fn from_pipeline(mut pipeline: Pipeline, opts: TransformOptions) -> Transform {
        pipeline.optimize();
        let (inputs, outputs) = (pipeline.inputs, pipeline.outputs);
        // Split trailing inverse curves into accurate output tables.
        let mut head = pipeline.stages.clone();
        let mut post = None;
        if let Some(Stage::InvCurves(cs)) = head.last()
            && cs.len() == outputs
        {
            let tables = cs
                .iter()
                .map(|c| {
                    let ys = (0..OUT_TABLE).map(|i| {
                        let u = i as f64 / (OUT_TABLE - 1) as f64;
                        u * u * u * u
                    });
                    c.inverse_table(ys).into_iter().map(|v| v.clamp(0.0, 1.0)).collect()
                })
                .collect();
            post = Some(Post { tables });
            head.pop();
            if matches!(head.last(), Some(Stage::Clamp01)) {
                head.pop();
            }
        }
        let head_pipe = Pipeline::new(inputs, head.clone());
        let core = match head.as_slice() {
            [] => Core::Shaper { curves8: Vec::new(), curves: Vec::new(), matrix: None },
            [Stage::Curves(cs)] if cs.len() == inputs => shaper(cs, None),
            [Stage::Matrix { rows, cols, m, offset }] => shaper(&[], Some((*rows, *cols, m, offset))),
            [Stage::Curves(cs), Stage::Matrix { rows, cols, m, offset }] if cs.len() == inputs => shaper(cs, Some((*rows, *cols, m, offset))),
            // Purely analytic heads (Lab/XYZ maths, matrices, curves) are evaluated exactly:
            // a grid would amplify interpolation error through steep output curves.
            _ if !head.iter().any(|s| matches!(s, Stage::Clut(_))) => Core::Exact,
            // Preserve each profile's own CLUT and interpolation. Resampling a composed
            // transform onto a 33³/17⁴ device grid loses shadow and black-generation detail.
            _ => crate::rgb_lut::RgbLut::compile(&head_pipe).map_or_else(|| Core::Lut(head_pipe), |p| Core::RgbLut(Box::new(p))),
        };
        Transform { inputs, outputs, opts, pipeline, core, post, white_fix: None }
    }

    /// Preserve exact device white in integer/fast-display conversions. Unlike a modified
    /// grid corner this does not perturb neighboring colors. Exact floats retain profile data.
    fn fix_white(&mut self, src: ColorSpace, dst: ColorSpace) {
        let (Some(sw), Some(mut dw)) = (device_white(src), device_white(dst)) else { return };
        if self.post.is_some() {
            // Output curves map 1 → 1 for additive spaces; the fast path holds pre-curve values.
            if !matches!(dst, ColorSpace::Rgb | ColorSpace::Gray) {
                return;
            }
            dw.iter_mut().for_each(|v| *v = 1.0);
        }
        if matches!(self.core, Core::Lut(_) | Core::RgbLut(_)) {
            self.white_fix = Some((sw, dw));
        }
    }

    pub fn inputs(&self) -> usize {
        self.inputs
    }
    pub fn outputs(&self) -> usize {
        self.outputs
    }
    pub fn options(&self) -> TransformOptions {
        self.opts
    }
    /// The exact evaluation pipeline.
    pub fn pipeline(&self) -> &Pipeline {
        &self.pipeline
    }

    /// A separable RGB transform for accurate GPU display conversion, when available.
    ///
    /// Reuses the input/matrix/output acceleration of the integer conversion path instead
    /// of interpolating final encoded RGB over a coarse 3D grid. Returns `None` for other
    /// channel counts, CLUTs, proofing stages, or invalid/unavailable table data, so callers
    /// can keep their existing display-LUT fallback. This is an SDR representation; see
    /// [`GpuMatrixShaper`] for the precise sampling and clamping contract.
    pub fn gpu_matrix_shaper(&self) -> Option<GpuMatrixShaper> {
        if self.inputs != 3 || self.outputs != 3 {
            return None;
        }
        let Core::Shaper { curves, matrix, .. } = &self.core else { return None };
        let mut rows = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        if let Some((nr, nc, coefficients, offsets)) = matrix {
            if *nr != 3 || *nc != 3 || coefficients.len() != 9 || offsets.len() != 3 {
                return None;
            }
            for (row, (coefficients, offset)) in rows.iter_mut().zip(coefficients.as_chunks::<3>().0.iter().zip(offsets)) {
                let [r, g, b] = coefficients;
                *row = [*r, *g, *b, *offset];
            }
        }
        GpuMatrixShaper::from_parts(rows, curves, self.post.as_ref().map(|p| p.tables.as_slice()))
    }

    /// Exact evaluation of one colour (`inputs` → `outputs` normalised values).
    #[inline]
    pub fn eval(&self, input: &[f32], out: &mut [f32]) {
        self.pipeline.eval(input, out);
    }

    /// Accelerated evaluation: sampled 1D shapers, or the original profile LUT stages.
    #[inline]
    pub fn eval_fast(&self, input: &[f32], out: &mut [f32]) {
        let mut mid = [0.0f32; 16];
        match &self.core {
            Core::Exact => return self.pipeline.eval(input, out),
            Core::RgbLut(head) => {
                if !self.white(input, out) {
                    head.eval(input, &mut mid);
                } else {
                    return;
                }
            }
            Core::Lut(head) => {
                if let Some((white, result)) = &self.white_fix
                    && input.get(..self.inputs) == Some(white.as_slice())
                {
                    out[..self.outputs].copy_from_slice(result);
                    return;
                }
                head.eval(input, &mut mid);
            }
            Core::Shaper { curves, matrix, .. } => {
                let mut v = [0.0f32; 16];
                for k in 0..self.inputs {
                    v[k] = if curves.is_empty() { input[k] } else { table(&curves[k], input[k]) };
                }
                apply_matrix(matrix, &v, &mut mid, self.inputs);
            }
        }
        self.finish(&mid, out);
    }

    #[inline]
    fn white(&self, input: &[f32], out: &mut [f32]) -> bool {
        if let Some((white, result)) = &self.white_fix
            && input.get(..self.inputs) == Some(white.as_slice())
        {
            out[..self.outputs].copy_from_slice(result);
            true
        } else {
            false
        }
    }
    #[inline]
    fn finish(&self, mid: &[f32], out: &mut [f32]) {
        match &self.post {
            Some(p) => {
                for k in 0..self.outputs {
                    out[k] = p.eval(k, mid[k]);
                }
            }
            None => out[..self.outputs].copy_from_slice(&mid[..self.outputs]),
        }
    }

    /// Converts float pixels. `src`/`dst` hold whole pixels of `src_stride`/`dst_stride`
    /// values; colour channels come first. Trailing channels are copied when `copy_extra`.
    pub fn convert_f32(&self, src: &[f32], src_stride: usize, dst: &mut [f32], dst_stride: usize, copy_extra: bool) {
        self.check(src_stride, dst_stride);
        let extra = extra_channels(self, src_stride, dst_stride, copy_extra);
        par_rows(src, src_stride, dst, dst_stride, |s, d| self.run_f32(s, src_stride, d, dst_stride, extra));
    }

    fn run_f32(&self, s: &[f32], ss: usize, d: &mut [f32], ds: usize, extra: usize) {
        let precise = self.opts.precise_float || matches!(self.core, Core::Exact);
        if precise
            && self.post.is_none()
            && let Core::RgbLut(core) = &self.core
        {
            let pixels = (s.len() / ss).min(d.len().checked_div(ds).unwrap_or(0));
            let mode = core.float_mode(s, ss, pixels);
            if core.precise_supported(mode) {
                for (sp, dp) in s.chunks_exact(ss).zip(d.chunks_exact_mut(ds)) {
                    core.eval_precise(sp, dp, mode);
                    dp[self.outputs..self.outputs + extra].copy_from_slice(&sp[self.inputs..self.inputs + extra]);
                }
                return;
            }
        }
        for (sp, dp) in s.chunks_exact(ss).zip(d.chunks_exact_mut(ds)) {
            if precise {
                self.pipeline.eval(sp, dp);
            } else {
                self.eval_fast(sp, dp);
            }
            for e in 0..extra {
                dp[self.outputs + e] = sp[self.inputs + e];
            }
        }
    }

    /// In-place float conversion; `stride ≥ max(inputs, outputs)`.
    pub fn apply(&self, buf: &mut [f32], stride: usize) {
        assert!(stride >= self.inputs.max(self.outputs), "stride too small");
        let precise = self.opts.precise_float || matches!(self.core, Core::Exact);
        let body = |chunk: &mut [f32]| {
            let mut out = [0.0f32; 16];
            if precise
                && self.post.is_none()
                && let Core::RgbLut(core) = &self.core
            {
                let mode = core.float_mode(chunk, stride, chunk.len() / stride);
                if core.precise_supported(mode) {
                    for p in chunk.chunks_exact_mut(stride) {
                        core.eval_precise(p, &mut out, mode);
                        p[..self.outputs].copy_from_slice(&out[..self.outputs]);
                    }
                    return;
                }
            }
            for p in chunk.chunks_exact_mut(stride) {
                if precise {
                    self.pipeline.eval(p, &mut out);
                } else {
                    self.eval_fast(p, &mut out);
                }
                p[..self.outputs].copy_from_slice(&out[..self.outputs]);
            }
        };
        par_inplace(buf, stride, body);
    }

    /// Converts 8-bit pixels (see [`Transform::convert_f32`] for the layout).
    pub fn convert_u8(&self, src: &[u8], src_stride: usize, dst: &mut [u8], dst_stride: usize, copy_extra: bool) {
        self.check(src_stride, dst_stride);
        let extra = extra_channels(self, src_stride, dst_stride, copy_extra);
        par_rows(src, src_stride, dst, dst_stride, |s, d| self.run_u8(s, src_stride, d, dst_stride, extra));
    }

    fn run_u8(&self, s: &[u8], ss: usize, d: &mut [u8], ds: usize, extra: usize) {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let mut mid = [0.0f32; 16];
        let mut out = [0.0f32; 16];
        match &self.core {
            Core::RgbLut(core) => {
                for (sp, dp) in s.chunks_exact(ss).zip(d.chunks_exact_mut(ds)) {
                    if !(sp[..3] == [255; 3] && self.white(&[1.0; 3], &mut out)) {
                        core.eval8(sp, &mut mid);
                        self.finish(&mid, &mut out);
                    }
                    if self.outputs == 4 {
                        let encoded = std::array::from_fn::<_, 4, _>(|c| q(out[c]));
                        dp[..4].copy_from_slice(&encoded);
                    } else {
                        for k in 0..self.outputs {
                            dp[k] = q(out[k]);
                        }
                    }
                    dp[self.outputs..self.outputs + extra].copy_from_slice(&sp[self.inputs..self.inputs + extra]);
                }
            }
            Core::Shaper { curves8, matrix, .. } => {
                let mut v = [0.0f32; 16];
                for (sp, dp) in s.chunks_exact(ss).zip(d.chunks_exact_mut(ds)) {
                    for k in 0..self.inputs {
                        v[k] = if curves8.is_empty() { sp[k] as f32 / 255.0 } else { curves8[k][sp[k] as usize] };
                    }
                    apply_matrix(matrix, &v, &mut mid, self.inputs);
                    self.finish(&mid, &mut out);
                    for k in 0..self.outputs {
                        dp[k] = q(out[k]);
                    }
                    for e in 0..extra {
                        dp[self.outputs + e] = sp[self.inputs + e];
                    }
                }
            }
            _ => {
                let mut inp = [0.0f32; 16];
                for (sp, dp) in s.chunks_exact(ss).zip(d.chunks_exact_mut(ds)) {
                    for k in 0..self.inputs {
                        inp[k] = sp[k] as f32 / 255.0;
                    }
                    self.eval_fast(&inp, &mut out);
                    for k in 0..self.outputs {
                        dp[k] = q(out[k]);
                    }
                    for e in 0..extra {
                        dp[self.outputs + e] = sp[self.inputs + e];
                    }
                }
            }
        }
    }

    /// Converts 16-bit pixels (see [`Transform::convert_f32`] for the layout).
    pub fn convert_u16(&self, src: &[u16], src_stride: usize, dst: &mut [u16], dst_stride: usize, copy_extra: bool) {
        self.check(src_stride, dst_stride);
        let extra = extra_channels(self, src_stride, dst_stride, copy_extra);
        par_rows(src, src_stride, dst, dst_stride, |s, d| self.run_u16(s, src_stride, d, dst_stride, extra));
    }

    fn run_u16(&self, s: &[u16], ss: usize, d: &mut [u16], ds: usize, extra: usize) {
        let mut inp = [0.0f32; 16];
        let mut out = [0.0f32; 16];
        let compiled = if let Core::RgbLut(core) = &self.core { Some((core, core.tables16(s.len() / ss))) } else { None };
        for (sp, dp) in s.chunks_exact(ss).zip(d.chunks_exact_mut(ds)) {
            if let Some((core, tables)) = compiled {
                if !(sp[..3] == [65535; 3] && self.white(&[1.0; 3], &mut out)) {
                    let mut mid = [0.0; 16];
                    if let Some(tables) = tables {
                        core.eval16(sp, tables, &mut mid);
                    } else {
                        let input = [sp[0] as f32 / 65535.0, sp[1] as f32 / 65535.0, sp[2] as f32 / 65535.0];
                        core.eval(&input, &mut mid);
                    }
                    self.finish(&mid, &mut out);
                }
            } else {
                for k in 0..self.inputs {
                    inp[k] = sp[k] as f32 / 65535.0;
                }
                self.eval_fast(&inp, &mut out);
            }
            for k in 0..self.outputs {
                dp[k] = (out[k].clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
            }
            for e in 0..extra {
                dp[self.outputs + e] = sp[self.inputs + e];
            }
        }
    }

    /// Converts many independent buffers of native-endian samples in one parallel pass (e.g.
    /// all tiles of a surface): far cheaper than one parallel call per small buffer. Each job
    /// is `(src bytes, dst bytes)` holding whole pixels of `src_stride`/`dst_stride` samples.
    pub fn convert_bytes_many(&self, sample: SampleKind, jobs: Vec<(&[u8], &mut [u8])>, src_stride: usize, dst_stride: usize, copy_extra: bool) {
        self.check(src_stride, dst_stride);
        let extra = extra_channels(self, src_stride, dst_stride, copy_extra);
        let run = |(s, d): (&[u8], &mut [u8])| match sample {
            SampleKind::U8 => self.run_u8(s, src_stride, d, dst_stride, extra),
            SampleKind::U16 => {
                let a: Vec<u16> = s.as_chunks::<2>().0.iter().map(|b| u16::from_ne_bytes([b[0], b[1]])).collect();
                let mut o: Vec<u16> = d.as_chunks::<2>().0.iter().map(|b| u16::from_ne_bytes([b[0], b[1]])).collect();
                self.run_u16(&a, src_stride, &mut o, dst_stride, extra);
                for (b, v) in d.as_chunks_mut::<2>().0.iter_mut().zip(o) {
                    b.copy_from_slice(&v.to_ne_bytes());
                }
            }
            SampleKind::F32 => {
                let a: Vec<f32> = s.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]])).collect();
                let mut o: Vec<f32> = d.as_chunks::<4>().0.iter().map(|b| f32::from_ne_bytes([b[0], b[1], b[2], b[3]])).collect();
                self.run_f32(&a, src_stride, &mut o, dst_stride, extra);
                for (b, v) in d.as_chunks_mut::<4>().0.iter_mut().zip(o) {
                    b.copy_from_slice(&v.to_ne_bytes());
                }
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            jobs.into_par_iter().for_each(run);
        }
        #[cfg(target_arch = "wasm32")]
        jobs.into_iter().for_each(run);
    }

    fn check(&self, ss: usize, ds: usize) {
        assert!(ss >= self.inputs && ds >= self.outputs, "pixel stride smaller than the channel count");
    }
}

fn device_white(cs: ColorSpace) -> Option<Vec<f32>> {
    Some(match cs {
        ColorSpace::Rgb => vec![1.0; 3],
        ColorSpace::Gray => vec![1.0],
        ColorSpace::Cmyk => vec![0.0; 4],
        ColorSpace::Cmy => vec![0.0; 3],
        ColorSpace::Lab => vec![1.0, 0.5, 0.5],
        _ => return None,
    })
}

fn extra_channels(t: &Transform, ss: usize, ds: usize, copy: bool) -> usize {
    if copy { (ss - t.inputs).min(ds - t.outputs) } else { 0 }
}

fn shaper(cs: &[Curve], matrix: Option<(usize, usize, &Vec<f64>, &Vec<f64>)>) -> Core {
    let curves8 = cs.iter().map(|c| std::array::from_fn(|i| c.eval64(i as f64 / 255.0) as f32)).collect();
    let curves = cs.iter().map(|c| (0..=TABLE_1D).map(|i| c.eval64(i as f64 / TABLE_1D as f64) as f32).collect()).collect();
    let matrix = matrix.map(|(r, c, m, o)| (r, c, m.iter().map(|v| *v as f32).collect(), o.iter().map(|v| *v as f32).collect()));
    Core::Shaper { curves8, curves, matrix }
}

#[inline]
fn table(t: &[f32], x: f32) -> f32 {
    // Sampled over [0, 1] with TABLE_1D segments; values outside extrapolate linearly from
    // the end segments so HDR floats stay usable in the fast path.
    let n = t.len() - 1;
    let p = x * n as f32;
    let i = (p.floor().max(0.0) as usize).min(n - 1);
    let f = p - i as f32;
    t[i] + (t[i + 1] - t[i]) * f
}

#[inline]
fn apply_matrix(m: &Option<(usize, usize, Vec<f32>, Vec<f32>)>, v: &[f32; 16], out: &mut [f32; 16], n: usize) {
    match m {
        None => out[..n].copy_from_slice(&v[..n]),
        Some((rows, cols, m, off)) => {
            for r in 0..*rows {
                let mut s = off[r];
                for c in 0..*cols {
                    s += m[r * cols + c] * v[c];
                }
                out[r] = s;
            }
        }
    }
}

// ------------------------------------------------------------ parallel helpers

#[cfg(not(target_arch = "wasm32"))]
const PAR_MIN_PIXELS: usize = 16 * 1024;
#[cfg(not(target_arch = "wasm32"))]
const PAR_CHUNK_PIXELS: usize = 8 * 1024;

#[cfg(not(target_arch = "wasm32"))]
fn par_rows<S: Sync, D: Send>(src: &[S], ss: usize, dst: &mut [D], ds: usize, f: impl Fn(&[S], &mut [D]) + Sync) {
    use rayon::prelude::*;
    let n = (src.len() / ss).min(dst.len() / ds);
    let (src, dst) = (&src[..n * ss], &mut dst[..n * ds]);
    if n < PAR_MIN_PIXELS {
        return f(src, dst);
    }
    src.par_chunks(PAR_CHUNK_PIXELS * ss).zip(dst.par_chunks_mut(PAR_CHUNK_PIXELS * ds)).for_each(|(s, d)| f(s, d));
}

#[cfg(target_arch = "wasm32")]
fn par_rows<S: Sync, D: Send>(src: &[S], ss: usize, dst: &mut [D], ds: usize, f: impl Fn(&[S], &mut [D]) + Sync) {
    let n = (src.len() / ss).min(dst.len() / ds);
    f(&src[..n * ss], &mut dst[..n * ds]);
}

#[cfg(not(target_arch = "wasm32"))]
fn par_inplace(buf: &mut [f32], stride: usize, f: impl Fn(&mut [f32]) + Sync) {
    use rayon::prelude::*;
    if buf.len() / stride < PAR_MIN_PIXELS {
        return f(buf);
    }
    buf.par_chunks_mut(PAR_CHUNK_PIXELS * stride).for_each(&f);
}

#[cfg(target_arch = "wasm32")]
fn par_inplace(buf: &mut [f32], _stride: usize, f: impl Fn(&mut [f32]) + Sync) {
    f(buf)
}

// ------------------------------------------------------------ linking

/// Stages from `src` device values to `dst` device values.
pub(crate) fn link_stages(src: &Profile, dst: &Profile, intent: Intent, bpc: bool) -> Result<Vec<Stage>, CmsError> {
    for p in [src, dst] {
        // A Lab DeviceLink stands in for an abstract profile only when it also ends in Lab.
        let lab_to_lab = p.color_space == ColorSpace::Lab && p.a2b.iter().flatten().all(|l| l.outputs == 3) && p.b2a.iter().flatten().all(|l| l.inputs == 3);
        if matches!(p.class, ProfileClass::DeviceLink | ProfileClass::NamedColor | ProfileClass::Abstract) && !lab_to_lab {
            return Err(CmsError::Unsupported(format!("{:?} profiles cannot be used as a source or destination", p.class)));
        }
    }
    let (mut stages, s_pcs) = src.device_to_pcs(intent)?;
    let (d_stages, d_pcs) = dst.pcs_to_device(intent)?;
    let adjust = connection(src, dst, intent, bpc)?;
    match adjust {
        Some((scale, offset)) => {
            if s_pcs == Pcs::Lab {
                stages.push(Stage::LabToXyz);
            }
            stages.push(Stage::Matrix { rows: 3, cols: 3, m: vec![scale[0], 0.0, 0.0, 0.0, scale[1], 0.0, 0.0, 0.0, scale[2]], offset: offset.to_vec() });
            if d_pcs == Pcs::Lab {
                stages.push(Stage::XyzToLab);
            }
        }
        None => match (s_pcs, d_pcs) {
            (Pcs::Lab, Pcs::Xyz) => stages.push(Stage::LabToXyz),
            (Pcs::Xyz, Pcs::Lab) => stages.push(Stage::XyzToLab),
            _ => {}
        },
    }
    stages.extend(d_stages);
    Ok(stages)
}

/// Per-component XYZ scale and offset applied in the PCS: absolute colorimetric media-white
/// scaling or black point compensation. `None` = identity.
/// Per-component XYZ `(scale, offset)`.
type Affine3 = ([f64; 3], [f64; 3]);

fn connection(src: &Profile, dst: &Profile, intent: Intent, bpc: bool) -> Result<Option<Affine3>, CmsError> {
    if intent == Intent::AbsoluteColorimetric {
        let (ws, wd) = (src.media_white(), dst.media_white());
        // `wtpt` comes straight from the file. A zero, negative or non-finite component would
        // make the scale NaN or infinite and poison every colour the transform produces, so a
        // profile with such a media white is refused for this intent instead.
        let usable = |w: &[f64; 3]| w.iter().all(|v| v.is_finite() && *v > 0.0);
        if !usable(&ws) || !usable(&wd) {
            return Err(CmsError::Invalid(format!("absolute colorimetric needs a positive media white point (source {ws:?}, destination {wd:?})")));
        }
        let s = [ws[0] / wd[0], ws[1] / wd[1], ws[2] / wd[2]];
        if s.iter().all(|v| (v - 1.0).abs() < 1e-6) {
            return Ok(None);
        }
        return Ok(Some((s, [0.0; 3])));
    }
    if !bpc && !(dst.version.0 >= 4 && matches!(intent, Intent::Perceptual | Intent::Saturation)) {
        return Ok(None);
    }
    let bs = black_point(src, intent, true)?;
    let bd = black_point(dst, intent, false)?;
    if (bs - bd).abs() < 1e-6 {
        return Ok(None);
    }
    // Neutral black points (luminance only, as in Adobe's BPC), mapped linearly in XYZ so that
    // the source black lands on the destination black and the white stays fixed.
    let w = math::D50;
    let mut scale = [1.0; 3];
    let mut offset = [0.0; 3];
    for i in 0..3 {
        let (s, d) = (bs * w[i], bd * w[i]);
        let a = (w[i] - d) / (w[i] - s);
        scale[i] = a;
        offset[i] = w[i] * (1.0 - a);
    }
    Ok(Some((scale, offset)))
}

/// Luminance (Y, D50-relative) of the profile's black point for `intent`.
///
/// Uses source colorants or perceptual CMYK black, and destination shadow-ramp fitting.
/// ICC v4 LUT perceptual/saturation intents use the reference-medium black. The `input`
/// flag selects source or destination estimation; it is not interchangeable for LUT profiles.
pub fn black_point(p: &Profile, intent: Intent, input: bool) -> Result<f64, CmsError> {
    crate::black_point::detect(p, intent, input)
}

// ------------------------------------------------------------ cache

type Key = (u64, u64, TransformOptions);

/// A cached transform with the ICC bytes of the profiles it was built from.
struct Entry {
    src: Arc<Vec<u8>>,
    dst: Arc<Vec<u8>>,
    transform: Arc<Transform>,
}

/// Process-wide cache of transforms keyed by profile content and options. The key is the
/// profiles' 64-bit hashes, which a crafted profile can share with another (#8613), so a hit
/// counts only when the bytes match too; a colliding pair gets its own, uncached transform.
pub fn cached(src: &Profile, dst: &Profile, opts: TransformOptions) -> Result<Arc<Transform>, CmsError> {
    static CACHE: OnceLock<Mutex<HashMap<Key, Entry>>> = OnceLock::new();
    let key = (src.content_hash(), dst.content_hash(), opts);
    let (src_bytes, dst_bytes) = (src.to_bytes(), dst.to_bytes());
    let cache = CACHE.get_or_init(Default::default);
    let hit = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key).map(|e| (e.src == src_bytes && e.dst == dst_bytes).then(|| e.transform.clone()));
    match hit {
        Some(Some(t)) => return Ok(t),
        Some(None) => return Ok(Arc::new(Transform::with_options(src, dst, opts)?)),
        None => {}
    }
    let t = Arc::new(Transform::with_options(src, dst, opts)?);
    let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
    if c.len() > 64 {
        c.clear();
    }
    c.insert(key, Entry { src: src_bytes, dst: dst_bytes, transform: t.clone() });
    Ok(t)
}

#[cfg(test)]
mod precise_float_buffer_tests {
    use super::*;
    #[test]
    fn cropped_byte_jobs_do_not_initialize_bulk_tone_tables() {
        let t = Transform::new(crate::Builtin::DisplayP3.profile(), crate::Builtin::CoatedCmyk.profile(), Intent::RelativeColorimetric, true).unwrap();
        let Core::RgbLut(core) = &t.core else {
            panic!("fixture must exercise compiled RGB");
        };
        let value = 12345.0_f32 / 65535.0;
        let input: Vec<u8> = (0..4096 * 3).flat_map(|_| value.to_ne_bytes()).collect();
        assert!(core.tables16(1).is_none());
        let mut empty = [];
        t.convert_bytes_many(SampleKind::F32, vec![(&input, &mut empty)], 3, 4, false);
        assert!(core.tables16(1).is_none());
        let mut one = [0_u8; 16];
        t.convert_bytes_many(SampleKind::F32, vec![(&input, &mut one)], 3, 4, false);
        assert!(core.tables16(1).is_none());
    }
}
