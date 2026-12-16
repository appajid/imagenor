//! Black endpoints and shadow fitting from the public ICC BPC procedure. These computations
//! use profile pipelines directly, so endpoint detection never recursively builds transforms.
use crate::{
    CmsError, ColorSpace, Intent, Pcs, Profile, math,
    pipeline::{Pipeline, Stage},
};
const REFERENCE_Y: f64 = 0.0034731;
fn lightness(y: f64) -> f64 {
    math::xyz_to_lab([y * math::D50[0], y, y * math::D50[2]], math::D50)[0]
}
fn luminance(l: f64) -> f64 {
    math::lab_to_xyz([l.clamp(0.0, 50.0), 0.0, 0.0], math::D50)[1]
}
fn lab(pipe: &Pipeline, pcs: Pcs, input: &[f32]) -> [f64; 3] {
    let mut out = [0.0; 16];
    pipe.eval(input, &mut out);
    let value = [f64::from(out[0]), f64::from(out[1]), f64::from(out[2])];
    if pcs == Pcs::Lab { value } else { math::xyz_to_lab(value, math::D50) }
}
fn to_lab(p: &Profile, intent: Intent) -> Result<(Pipeline, Pcs), CmsError> {
    let (st, pcs) = p.device_to_pcs(intent)?;
    Ok((Pipeline::new(p.channels(), st), pcs))
}
fn from_lab(p: &Profile, intent: Intent) -> Result<Pipeline, CmsError> {
    let (mut st, pcs) = p.pcs_to_device(intent)?;
    if pcs == Pcs::Xyz {
        st.insert(0, Stage::LabToXyz);
    }
    Ok(Pipeline::new(3, st))
}
fn darkest(p: &Profile, pipe: &Pipeline, pcs: Pcs) -> [f32; 16] {
    let mut chosen = [0.0; 16];
    let mut minimum = f64::INFINITY;
    let candidates: &[&[f32]] = match p.color_space {
        ColorSpace::Gray => &[&[0.0], &[1.0]],
        ColorSpace::Rgb => &[&[0.0, 0.0, 0.0], &[1.0, 1.0, 1.0]],
        ColorSpace::Cmyk => &[&[0.0, 0.0, 0.0, 0.0], &[1.0, 1.0, 1.0, 1.0], &[0.0, 0.0, 0.0, 1.0], &[1.0, 1.0, 1.0, 0.0]],
        _ => &[],
    };
    for candidate in candidates {
        let l = lab(pipe, pcs, candidate)[0];
        if l.is_finite() && l < minimum {
            minimum = l;
            chosen[..candidate.len()].copy_from_slice(candidate);
        }
    }
    chosen
}
fn local_black(p: &Profile, pipe: &Pipeline, pcs: Pcs) -> [f32; 16] {
    if p.color_space == ColorSpace::Cmyk
        && let Ok(back) = from_lab(p, Intent::Perceptual)
    {
        let mut dev = [0.0; 16];
        // ICC v4 perceptual links include the reference-medium black mapping, even when
        // optional colorimetric BPC is off. The identity Lab source has zero black.
        let l = if p.version.0 >= 4 { lightness(REFERENCE_Y) as f32 } else { 0.0 };
        back.eval(&[l, 0.0, 0.0], &mut dev);
        return dev;
    }
    darkest(p, pipe, pcs)
}
pub(crate) fn detect(p: &Profile, intent: Intent, input: bool) -> Result<f64, CmsError> {
    if matches!(p.color_space, ColorSpace::Lab | ColorSpace::Xyz) || intent == Intent::AbsoluteColorimetric {
        return Ok(0.0);
    }
    let lut = p.a2b.iter().any(Option::is_some);
    if lut && p.version.0 >= 4 && matches!(intent, Intent::Perceptual | Intent::Saturation) {
        return Ok(REFERENCE_Y);
    }
    let (forward, pcs) = to_lab(p, intent)?;
    let dev = if input && !(intent == Intent::RelativeColorimetric && p.class == crate::profile::ProfileClass::Output && p.color_space == ColorSpace::Cmyk) {
        darkest(p, &forward, pcs)
    } else {
        local_black(p, &forward, pcs)
    };
    let mut initial = lab(&forward, pcs, &dev[..p.channels()]);
    if initial.iter().any(|v| !v.is_finite()) {
        return Ok(0.0);
    }
    initial[0] = initial[0].clamp(0.0, 50.0);
    if input || !lut {
        return Ok(luminance(initial[0]));
    }
    if intent != Intent::RelativeColorimetric {
        initial = [0.0; 3];
    }
    if p.color_space == ColorSpace::Cmyk {
        initial[1] = 0.0;
        initial[2] = 0.0;
    }
    let reverse = from_lab(p, intent)?;
    let (forward, pcs) = to_lab(p, Intent::RelativeColorimetric)?;
    let mut ramp = [0.0; 256];
    for (i, y) in ramp.iter_mut().enumerate() {
        let t = i as f64 / 255.0;
        let x = [(100.0 * t) as f32, ((1.0 - t) * initial[1].clamp(-50.0, 50.0)) as f32, ((1.0 - t) * initial[2].clamp(-50.0, 50.0)) as f32];
        let mut dev = [0.0; 16];
        reverse.eval(&x, &mut dev);
        *y = lab(&forward, pcs, &dev[..p.channels()])[0];
    }
    Ok(luminance(fit_ramp(&mut ramp, intent, initial[0])))
}
/// Fit the positive-gradient root of the shadow response; constant, sparse and singular
/// ramps have no usable black endpoint. All work is bounded by the 256 ramp samples.
fn fit_ramp(ramp: &mut [f64; 256], intent: Intent, initial: f64) -> f64 {
    if ramp.iter().any(|v| !v.is_finite()) {
        return 0.0;
    }
    for i in (0..255).rev() {
        ramp[i] = ramp[i].min(ramp[i + 1]);
    }
    let (low, high) = (ramp[0], ramp[255]);
    if high - low <= 1e-12 {
        return 0.0;
    }
    if intent == Intent::RelativeColorimetric
        && ramp.iter().enumerate().all(|(i, y)| {
            let x = i as f64 * 100.0 / 255.0;
            x <= low + 0.2 * (high - low) || (x - y).abs() < 4.0
        })
    {
        return initial;
    }
    let (min, max) = if intent == Intent::RelativeColorimetric { (0.1, 0.5) } else { (0.03, 0.25) };
    let mut moments = [0.0; 5];
    let mut rhs = [0.0; 3];
    let mut count = 0;
    for (i, value) in ramp.iter().enumerate() {
        let y = (value - low) / (high - low);
        if !(min..max).contains(&y) {
            continue;
        }
        let x = i as f64 / 255.0;
        let mut power = 1.0;
        for k in 0..5 {
            moments[k] += power;
            if k < 3 {
                rhs[k] += power * y;
            }
            power *= x;
        }
        count += 1;
    }
    if count < 3 {
        return 0.0;
    }
    let mut system = [[0.0; 4]; 3];
    for row in 0..3 {
        system[row][..3].copy_from_slice(&moments[row..row + 3]);
        system[row][3] = rhs[row];
    }
    // Partial-pivot elimination on the fixed-size normal equations.
    for col in 0..3 {
        let mut pivot = col;
        for row in col + 1..3 {
            if system[row][col].abs() > system[pivot][col].abs() {
                pivot = row;
            }
        }
        if system[pivot][col].abs() < 1e-12 {
            return 0.0;
        }
        system.swap(col, pivot);
        let divisor = system[col][col];
        for value in &mut system[col][col..] {
            *value /= divisor;
        }
        for row in 0..3 {
            if row == col {
                continue;
            }
            let factor = system[row][col];
            let pivot_values = system[col];
            for (value, pivot_value) in system[row][col..].iter_mut().zip(&pivot_values[col..]) {
                *value -= factor * pivot_value;
            }
        }
    }
    let (c, b, a) = (system[0][3], system[1][3], system[2][3]);
    let root = if a.abs() < 1e-6 {
        if b.abs() < 1e-12 {
            return 0.0;
        }
        -c / b
    } else {
        let discriminant = b * b - 4.0 * a * c;
        if discriminant <= 0.0 {
            return 0.0;
        }
        let denominator = -b - discriminant.sqrt();
        if denominator.abs() > 1e-12 { 2.0 * c / denominator } else { (-b + discriminant.sqrt()) / (2.0 * a) }
    };
    if root.is_finite() { (root * 100.0).clamp(0.0, 50.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inverse_rgb_polarity_and_lightness_cap() {
        let mut p = crate::Builtin::Srgb.profile().clone();
        p.trc = Some(std::array::from_fn(|_| crate::Curve::Table(vec![1.0, 0.0])));
        assert!(detect(&p, Intent::RelativeColorimetric, true).unwrap() < 1e-8);
        p.trc = Some(std::array::from_fn(|_| crate::Curve::Table(vec![0.8, 1.0])));
        let y = detect(&p, Intent::RelativeColorimetric, true).unwrap();
        assert!((y - luminance(50.0)).abs() < 1e-6, "{y}");
    }
    #[test]
    fn quadratic_shadow_root_and_cap() {
        for (root, expected) in [(12.0_f64, 12.0), (60.0, 50.0)] {
            for intent in [Intent::RelativeColorimetric, Intent::Saturation] {
                let mut ramp = std::array::from_fn(|i| {
                    let x = (i as f64 * 100.0 / 255.0 - root).max(0.0);
                    3.0 + 97.0 * x * (x + 40.0) / ((100.0 - root) * (140.0 - root))
                });
                assert!((fit_ramp(&mut ramp, intent, 0.0) - expected).abs() < 0.001);
            }
        }
    }
    #[test]
    fn straight_and_unusable_ramps() {
        let mut straight = std::array::from_fn(|i| (i as f64 * 100.0 / 255.0).max(7.0));
        assert_eq!(fit_ramp(&mut straight, Intent::RelativeColorimetric, 7.0), 7.0);
        for mut ramp in [[4.0; 256], std::array::from_fn(|i| 255.0 - i as f64), [f64::NAN; 256], std::array::from_fn(|i| if i < 254 { 0.0 } else { 100.0 })] {
            assert_eq!(fit_ramp(&mut ramp, Intent::Saturation, 0.0), 0.0);
        }
    }
}
