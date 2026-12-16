//! Compiled RGB shaper/XYZ/Lab prefix. The destination profile LUT is never resampled.
use crate::{
    curve::Curve,
    math,
    pipeline::{Pipeline, Stage},
};
use std::sync::OnceLock;
#[derive(Debug)]
pub(crate) struct RgbLut {
    curves: [Curve; 3],
    contrib8: [[[f64; 3]; 256]; 3],
    codes16: OnceLock<[Vec<f32>; 3]>,
    matrix: [[f64; 4]; 3],
    tail: Tail,
    lab_table: &'static [f32],
}
#[derive(Debug)]
enum Tail {
    Direct { clut: crate::clut::Clut, scale: [f32; 3] },
    Shaped(Box<ShapedTail>),
    Stages(Pipeline),
}
/// Exact ICC table stages around a Lab-indexed four-channel CLUT.
#[derive(Debug)]
struct ShapedTail {
    scale: [f32; 3],
    input: [Vec<f32>; 3],
    clut: crate::clut::Clut,
    output: [Vec<f32>; 4],
}
impl ShapedTail {
    fn compile(stages: &[Stage]) -> Option<Self> {
        let [encoding, Stage::Curves(input), Stage::Clut(clut), Stage::Curves(output)] = stages else {
            return None;
        };
        if clut.inputs != 3 || clut.outputs != 4 || !clut.trilinear {
            return None;
        }
        let scale = match encoding {
            Stage::EncodeLabV2 => [100.0 * 65535.0 / 65280.0, 255.0 * 65535.0 / 65280.0, 255.0 * 65535.0 / 65280.0],
            Stage::EncodeLabV4 => [100.0, 255.0, 255.0],
            _ => return None,
        };
        fn tables<const N: usize>(curves: &[Curve]) -> Option<[Vec<f32>; N]> {
            if curves.len() != N {
                return None;
            }
            curves.iter().map(|c| if let Curve::Table(t) = c { Some(t.clone()) } else { None }).collect::<Option<Vec<_>>>()?.try_into().ok()
        }
        Some(Self { scale, input: tables(input)?, clut: clut.clone(), output: tables(output)? })
    }
    #[inline]
    fn eval(&self, lab: [f32; 3], out: &mut [f32]) {
        let encoded =
            [(lab[0] / self.scale[0]).clamp(0.0, 1.0), ((lab[1] + 128.0) / self.scale[1]).clamp(0.0, 1.0), ((lab[2] + 128.0) / self.scale[2]).clamp(0.0, 1.0)];
        let input = std::array::from_fn::<_, 3, _>(|c| crate::curve::table(&self.input[c], encoded[c]));
        let mut colors = [0.0; 4];
        self.clut.eval_trilinear(&input, &mut colors);
        for (c, v) in colors.into_iter().enumerate() {
            out[c] = crate::curve::table(&self.output[c], v);
        }
    }
}
/// Exact input-domain selection. Every value is rechecked before a cached result is used.
#[derive(Clone, Copy)]
pub(crate) enum FloatMode<'a> {
    Analytic,
    From8,
    From16(&'a [Vec<f32>; 3]),
}

#[inline]
fn code8(x: f32) -> Option<usize> {
    let q = (x * 255.0).round() as u8;
    ((f32::from(q) / 255.0).to_bits() == x.to_bits()).then_some(usize::from(q))
}
#[inline]
fn code16(x: f32) -> Option<usize> {
    let q = (x * 65535.0).round() as u16;
    ((f32::from(q) / 65535.0).to_bits() == x.to_bits()).then_some(usize::from(q))
}
#[inline]
fn codes8(p: &[f32]) -> Option<[usize; 3]> {
    let p = p.get(..3)?;
    Some([code8(p[0])?, code8(p[1])?, code8(p[2])?])
}

impl RgbLut {
    pub(crate) fn compile(p: &Pipeline) -> Option<Self> {
        if p.inputs != 3 {
            return None;
        }
        let (curves, stages) = match p.stages.as_slice() {
            [Stage::Curves(c), rest @ ..] if c.len() == 3 => (std::array::from_fn(|i| c[i].clone()), rest),
            rest => (std::array::from_fn(|_| Curve::Identity), rest),
        };
        let [Stage::Matrix { rows: 3, cols: 3, m, offset }, Stage::XyzToLab, rest @ ..] = stages else {
            return None;
        };
        if m.len() != 9 || offset.len() != 3 || !rest.iter().any(|s| matches!(s, Stage::Clut(_))) {
            return None;
        }
        let codes8: [[f32; 256]; 3] = std::array::from_fn(|c| std::array::from_fn(|i| curves[c].eval(i as f32 / 255.0)));
        let matrix: [[f64; 4]; 3] = std::array::from_fn(|r| [m[r * 3], m[r * 3 + 1], m[r * 3 + 2], offset[r]]);
        let contrib8 = std::array::from_fn(|c| std::array::from_fn(|i| std::array::from_fn(|r| matrix[r][c] * f64::from(codes8[c][i]))));
        let tail = match rest {
            [Stage::EncodeLabV2, Stage::Clut(c)] if c.inputs == 3 && c.trilinear && c.outputs == 4 => {
                Tail::Direct { clut: c.clone(), scale: [100.0 * 65535.0 / 65280.0, 255.0 * 65535.0 / 65280.0, 255.0 * 65535.0 / 65280.0] }
            }
            [Stage::EncodeLabV4, Stage::Clut(c)] if c.inputs == 3 && c.trilinear && c.outputs == 4 => {
                Tail::Direct { clut: c.clone(), scale: [100.0, 255.0, 255.0] }
            }
            _ => ShapedTail::compile(rest).map_or_else(|| Tail::Stages(Pipeline::new(3, rest.to_vec())), |tail| Tail::Shaped(Box::new(tail))),
        };
        Some(Self { curves, contrib8, codes16: OnceLock::new(), matrix, tail, lab_table: lab_table() })
    }
    pub(crate) fn tables16(&self, pixels: usize) -> Option<&[Vec<f32>; 3]> {
        // Single colors and small swatches should not pay for 196,608 curve evaluations.
        if pixels < 1024 {
            return self.codes16.get();
        }
        Some(self.codes16.get_or_init(|| std::array::from_fn(|c| (0..=65535).map(|i| self.curves[c].eval(i as f32 / 65535.0)).collect())))
    }
    pub(crate) fn float_mode(&self, pixels: &[f32], stride: usize, pixel_count: usize) -> FloatMode<'_> {
        if stride < 3 {
            return FloatMode::Analytic;
        }
        let pixel_count = pixel_count.min(pixels.len() / stride);
        if pixel_count == 0 {
            return FloatMode::Analytic;
        }
        let step = (pixel_count / 64).max(1);
        let mut count = 0;
        let mut from8 = 0;
        let mut from16 = 0;
        for p in pixels.chunks_exact(stride).take(pixel_count).step_by(step).take(64) {
            count += 1;
            if codes8(p).is_some() {
                from8 += 1;
                from16 += 1;
            } else if p[..3].iter().all(|x| code16(*x).is_some()) {
                from16 += 1;
            }
        }
        if count == 0 {
            return FloatMode::Analytic;
        }
        if from8 * 2 >= count && from8 == from16 {
            return FloatMode::From8;
        }
        if from16 * 2 >= count
            && let Some(tables) = self.tables16(pixel_count)
        {
            return FloatMode::From16(tables);
        }
        if from8 * 2 >= count {
            return FloatMode::From8;
        }
        FloatMode::Analytic
    }
    /// Complex analytic tails retain the reference evaluator unless exact tone reuse helps.
    pub(crate) fn precise_supported(&self, mode: FloatMode<'_>) -> bool {
        matches!(self.tail, Tail::Direct { .. } | Tail::Shaped(_)) || !matches!(mode, FloatMode::Analytic)
    }
    /// Fuses dispatch only: identical tone evaluations, f64 summation, and CIE math.
    /// Lookup is allowed solely when the incoming float bits equal the cached input bits.
    #[inline]
    pub(crate) fn eval_precise(&self, p: &[f32], out: &mut [f32], mode: FloatMode<'_>) {
        let cached8 = if matches!(mode, FloatMode::From8) { codes8(p) } else { None };
        let xyz = if let Some(code) = cached8 {
            let a = self.contrib8[0][code[0]];
            let b = self.contrib8[1][code[1]];
            let c = self.contrib8[2][code[2]];
            std::array::from_fn(|r| (((self.matrix[r][3] + a[r]) + b[r]) + c[r]) as f32)
        } else {
            let values: [f32; 3] = std::array::from_fn(|c| match mode {
                FloatMode::From16(tables) => code16(p[c]).map_or_else(|| self.curves[c].eval(p[c]), |i| tables[c][i]),
                _ => self.curves[c].eval(p[c]),
            });
            std::array::from_fn(|r| {
                let m = self.matrix[r];
                let mut sum = m[3];
                for c in 0..3 {
                    sum += m[c] * f64::from(values[c]);
                }
                sum as f32
            })
        };
        self.eval_tail(math::xyz_to_lab_f32(xyz), out);
    }
    #[inline]
    pub(crate) fn eval8(&self, p: &[u8], out: &mut [f32]) {
        let a = self.contrib8[0][usize::from(p[0])];
        let b = self.contrib8[1][usize::from(p[1])];
        let c = self.contrib8[2][usize::from(p[2])];
        self.finish_xyz(std::array::from_fn(|r| (((self.matrix[r][3] + a[r]) + b[r]) + c[r]) as f32), out);
    }
    #[inline]
    pub(crate) fn eval16(&self, p: &[u16], tables: &[Vec<f32>; 3], out: &mut [f32]) {
        self.finish(std::array::from_fn(|c| tables[c][usize::from(p[c])]), out);
    }
    #[inline]
    pub(crate) fn eval(&self, p: &[f32], out: &mut [f32]) {
        self.finish(std::array::from_fn(|c| self.curves[c].eval(p[c])), out);
    }
    #[inline]
    fn finish(&self, v: [f32; 3], out: &mut [f32]) {
        let xyz = std::array::from_fn(|r| {
            let m = self.matrix[r];
            // Preserve the reference matrix's f64 accumulation order.
            let mut sum = m[3];
            for c in 0..3 {
                sum += m[c] * f64::from(v[c]);
            }
            sum as f32
        });
        self.finish_xyz(xyz, out);
    }
    #[inline]
    fn finish_xyz(&self, xyz: [f32; 3], out: &mut [f32]) {
        let lab = lab(xyz, self.lab_table);
        match &self.tail {
            Tail::Direct { clut, scale } => {
                let encoded =
                    [(lab[0] / scale[0]).clamp(0.0, 1.0), ((lab[1] + 128.0) / scale[1]).clamp(0.0, 1.0), ((lab[2] + 128.0) / scale[2]).clamp(0.0, 1.0)];
                clut.eval_trilinear(&encoded, out);
            }
            Tail::Shaped(tail) => tail.eval(lab, out),
            Tail::Stages(tail) => tail.eval(&lab, out),
        }
    }
    #[inline]
    fn eval_tail(&self, lab: [f32; 3], out: &mut [f32]) {
        match &self.tail {
            Tail::Direct { clut, scale } => {
                let encoded =
                    [(lab[0] / scale[0]).clamp(0.0, 1.0), ((lab[1] + 128.0) / scale[1]).clamp(0.0, 1.0), ((lab[2] + 128.0) / scale[2]).clamp(0.0, 1.0)];
                clut.eval_trilinear(&encoded, out);
            }
            Tail::Shaped(tail) => tail.eval(lab, out),
            Tail::Stages(tail) => tail.eval(&lab, out),
        }
    }
}
const LAB_INTERVALS: usize = 65536;
fn lab_table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| (0..=LAB_INTERVALS).map(|i| lab_f(i as f32 * 2.0 / LAB_INTERVALS as f32)).collect())
}
#[inline]
fn lab_f(t: f32) -> f32 {
    if t > 216.0 / 24389.0 { t.cbrt() } else { ((24389.0 / 27.0) * t + 16.0) / 116.0 }
}
#[inline]
fn lab(xyz: [f32; 3], table: &[f32]) -> [f32; 3] {
    let f = |t: f32| {
        if t > 216.0 / 24389.0 && t < 2.0 {
            let p = t * (LAB_INTERVALS as f32 / 2.0);
            let i = (p as usize).min(LAB_INTERVALS - 1);
            let a = table[i];
            a + (table[i + 1] - a) * (p - i as f32)
        } else {
            lab_f(t)
        }
    };
    let x = f(xyz[0] / math::D50[0] as f32);
    let y = f(xyz[1]);
    let z = f(xyz[2] / math::D50[2] as f32);
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}
#[cfg(test)]
mod tests {
    use super::*;
    fn precise_core() -> RgbLut {
        let t = crate::Transform::new(crate::Builtin::DisplayP3.profile(), crate::Builtin::CoatedCmyk.profile(), crate::Intent::RelativeColorimetric, true)
            .unwrap();
        RgbLut::compile(t.pipeline()).unwrap()
    }
    fn shaped_stages(encoding: Stage) -> Vec<Stage> {
        let mut clut = crate::clut::Clut::sample(vec![3; 3], 4, |v, out| {
            out[0] = v[0];
            out[1] = v[1] * v[2];
            out[2] = (v[0] + v[2]) * 0.5;
            out[3] = v[0] * v[1] * v[2];
        });
        clut.trilinear = true;
        vec![
            encoding,
            Stage::Curves(vec![Curve::Table(vec![]), Curve::Table(vec![0.37]), Curve::Table(vec![-0.1, 0.2, 0.7, 1.1])]),
            Stage::Clut(clut),
            Stage::Curves(vec![Curve::Table(vec![0.0, 0.04, 0.5, 1.0]), Curve::Table(vec![]), Curve::Table(vec![0.2]), Curve::Table(vec![1.0, 0.7, 0.1, 0.0])]),
        ]
    }
    #[test]
    fn compiled_shaped_tail_is_bitwise_identical_to_original_stages() {
        for encoding in [Stage::EncodeLabV2, Stage::EncodeLabV4] {
            let stages = shaped_stages(encoding);
            let compiled = ShapedTail::compile(&stages).unwrap();
            let reference = Pipeline::new(3, stages);
            for i in -256..=512 {
                let lab = [i as f32 * 0.3, i as f32 * 0.8 - 128.0, 127.0 - i as f32 * 0.9];
                let mut actual = [0.0; 4];
                let mut expected = [0.0; 4];
                compiled.eval(lab, &mut actual);
                reference.eval(&lab, &mut expected);
                assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits));
            }
        }
    }
    #[test]
    fn shaped_tail_requires_supported_encoding_dimensions_and_tables() {
        let stages = shaped_stages(Stage::EncodeLabV4);
        let mut bad = stages.clone();
        bad[0] = Stage::EncodeXyz;
        assert!(ShapedTail::compile(&bad).is_none());
        let mut bad = stages.clone();
        if let Stage::Curves(c) = &mut bad[1] {
            c.pop();
        }
        assert!(ShapedTail::compile(&bad).is_none());
        let mut bad = stages.clone();
        if let Stage::Curves(c) = &mut bad[3] {
            c[0] = Curve::Gamma(2.2);
        }
        assert!(ShapedTail::compile(&bad).is_none());
        let mut bad = stages.clone();
        if let Stage::Clut(c) = &mut bad[2] {
            c.trilinear = false;
        }
        assert!(ShapedTail::compile(&bad).is_none());
        let mut bad = stages;
        if let Stage::Clut(c) = &mut bad[2] {
            c.inputs = 4;
        }
        assert!(ShapedTail::compile(&bad).is_none());
    }
    #[test]
    fn sparse_canonical_prefix_does_not_build_a_bulk_cache() {
        let core = precise_core();
        let mut data = vec![0.1234567; 2048 * 3];
        data[..128 * 3].fill(12345.0 / 65535.0);
        assert!(matches!(core.float_mode(&data, 3, 2048), FloatMode::Analytic));
        assert!(core.codes16.get().is_none());
        assert!(core.precise_supported(FloatMode::Analytic));
        let gracol = crate::bundled::find("gracol-2013-crpc6").unwrap().profile().unwrap();
        let transform = crate::Transform::new(crate::Builtin::DisplayP3.profile(), &gracol, crate::Intent::RelativeColorimetric, true).unwrap();
        let complex = RgbLut::compile(transform.pipeline()).unwrap();
        assert!(matches!(complex.tail, Tail::Shaped(_)));
        assert!(complex.precise_supported(FloatMode::Analytic));
        assert!(complex.precise_supported(FloatMode::From8));
    }
    #[test]
    fn exact_float_modes_keep_asymmetric_channel_curves() {
        let mut clut = crate::clut::Clut::sample(vec![2; 3], 4, |v, out| {
            out[..3].copy_from_slice(v);
            out[3] = (v[0] + v[1] + v[2]) / 3.0;
        });
        clut.trilinear = true;
        let pipeline = Pipeline::new(
            3,
            vec![
                Stage::Curves(vec![Curve::Gamma(1.8), Curve::Gamma(2.4), Curve::Table(vec![0.0, 0.08, 0.45, 1.0])]),
                Stage::matrix3(&[[0.4, 0.3, 0.1], [0.2, 0.6, 0.1], [0.05, 0.1, 0.7]]),
                Stage::XyzToLab,
                Stage::EncodeLabV4,
                Stage::Clut(clut),
            ],
        );
        let core = RgbLut::compile(&pipeline).unwrap();
        let tables = core.tables16(2048).unwrap();
        for mode in [FloatMode::Analytic, FloatMode::From8, FloatMode::From16(tables)] {
            for p in [[51.0 / 255.0, 102.0 / 255.0, 204.0 / 255.0], [12345.0 / 65535.0, 23456.0 / 65535.0, 45678.0 / 65535.0], [-0.25, 0.3, 1.25]] {
                let mut output = [0.0; 4];
                let mut reference = [0.0; 4];
                core.eval_precise(&p, &mut output, mode);
                pipeline.eval(&p, &mut reference);
                assert_eq!(output.map(f32::to_bits), reference.map(f32::to_bits));
            }
        }
    }
    #[test]
    fn float_domains_require_exact_bits_and_defer_small_tables() {
        for i in 0..=255_u8 {
            assert_eq!(code8(f32::from(i) / 255.0), Some(usize::from(i)));
            assert!(code8(f32::from_bits((f32::from(i) / 255.0).to_bits() + 1)).is_none());
        }
        for i in 0..=65535_u16 {
            assert_eq!(code16(f32::from(i) / 65535.0), Some(usize::from(i)));
            assert!(code16(f32::from_bits((f32::from(i) / 65535.0).to_bits() + 1)).is_none());
        }
        for x in [-0.0, -0.1, 1.1, f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::from_bits(1)] {
            assert!(code8(x).is_none());
            assert!(code16(x).is_none());
        }
        let core = precise_core();
        let eight = vec![128.0 / 255.0; 6144];
        let sixteen = vec![12345.0 / 65535.0; 6144];
        let real = vec![0.1234567; 6144];
        assert!(matches!(core.float_mode(&eight, 3, 2048), FloatMode::From8));
        assert!(matches!(core.float_mode(&sixteen, 3, 1), FloatMode::Analytic));
        assert!(core.codes16.get().is_none());
        assert!(matches!(core.float_mode(&real, 3, 2048), FloatMode::Analytic));
        assert!(matches!(core.float_mode(&sixteen, 3, 0), FloatMode::Analytic));
        assert!(core.codes16.get().is_none());
        assert!(matches!(core.float_mode(&sixteen, 3, 2048), FloatMode::From16(_)));
        assert!(matches!(core.float_mode(&eight, 0, 2048), FloatMode::Analytic));
    }
    #[test]
    fn exact_float_cache_modes_recheck_changed_values() {
        let t = crate::Transform::new(crate::Builtin::DisplayP3.profile(), crate::Builtin::CoatedCmyk.profile(), crate::Intent::RelativeColorimetric, true)
            .unwrap();
        let core = precise_core();
        let tables = core.tables16(2048).unwrap();
        let points = [
            [51.0 / 255.0, 128.0 / 255.0, 204.0 / 255.0],
            [12345.0 / 65535.0, 54321.0 / 65535.0, 1.0],
            [-0.0, 0.1234567, 1.7],
            [-0.25, 0.3, 1.25],
            [f32::from_bits(1), 0.5, 0.8],
            [0.04, 0.04045, 0.04046],
        ];
        for mode in [FloatMode::Analytic, FloatMode::From8, FloatMode::From16(tables)] {
            for p in points {
                let mut actual = [0.0; 4];
                let mut expected = [0.0; 4];
                core.eval_precise(&p, &mut actual, mode);
                t.pipeline().eval(&p, &mut expected);
                assert_eq!(actual.map(f32::to_bits), expected.map(f32::to_bits), "{p:?}");
            }
        }
    }
    #[test]
    fn mismatched_custom_clut_uses_padded_pipeline_fallback() {
        let mut clut = crate::clut::Clut::sample(vec![2; 4], 4, |v, out| out.copy_from_slice(v));
        clut.trilinear = true;
        let pipe = Pipeline::new(
            3,
            vec![
                Stage::Curves(vec![Curve::Gamma(2.0); 3]),
                Stage::matrix3(&[[0.5, 0.0, 0.0], [0.0, 0.5, 0.0], [0.0, 0.0, 0.5]]),
                Stage::XyzToLab,
                Stage::EncodeLabV4,
                Stage::Clut(clut),
            ],
        );
        let compiled = RgbLut::compile(&pipe).unwrap();
        assert!(matches!(compiled.tail, Tail::Stages(_)));
        let mut got = [0.0; 4];
        let mut expected = [0.0; 4];
        compiled.eval8(&[51, 102, 153], &mut got);
        pipe.eval(&[0.2, 0.4, 0.6], &mut expected);
        for (a, b) in got.into_iter().zip(expected) {
            assert!((a - b).abs() < 0.0001);
        }
    }
    #[test]
    fn small_u16_calls_defer_exact_tables() {
        let t = crate::Transform::new(crate::Builtin::DisplayP3.profile(), crate::Builtin::CoatedCmyk.profile(), crate::Intent::RelativeColorimetric, true)
            .unwrap();
        let core = RgbLut::compile(t.pipeline()).unwrap();
        assert!(core.tables16(1).is_none());
        let tables = core.tables16(1024).unwrap();
        for (c, table) in tables.iter().enumerate() {
            for (i, v) in table.iter().enumerate() {
                assert_eq!(*v, core.curves[c].eval(i as f32 / 65535.0));
            }
        }
        assert!(core.tables16(1).is_some());
    }
    #[test]
    fn compiled_lab_tracks_reference_across_toe_and_wide_gamut() {
        for i in -1000..=100000 {
            let v = i as f32 / 10000.0;
            let xyz = [v * 0.9642, v * 0.7, v * 0.3 - 0.005];
            let a = lab(xyz, lab_table());
            let b = math::xyz_to_lab_f32(xyz);
            for (a, b) in a.into_iter().zip(b) {
                assert!((a - b).abs() < 0.00025, "{v}: {a} vs {b}");
            }
        }
    }
}
