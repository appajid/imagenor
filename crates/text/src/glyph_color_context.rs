//! Native document ICC context for intrinsic font colors and resolved foreground inks.
use imagenor_cms::{Builtin, ColorSpace, Intent, Profile, Transform};
use imagenor_color::{Color, ColorMode, PixelFormat};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, Mutex, OnceLock},
};
#[derive(Debug)]
struct Space {
    hash: u64,
    mode: ColorMode,
    raw: Vec<u8>,
    to_srgb: Transform,
    from_srgb: Transform,
}
static CACHE: Mutex<Vec<Arc<Space>>> = Mutex::new(Vec::new());
const CACHE_ENTRIES: usize = 8;
const CACHE_SOURCE_BYTES: usize = 16 << 20;
#[derive(Clone, Debug)]
pub struct Context {
    format: PixelFormat,
    space: Option<Arc<Space>>,
}
impl Context {
    pub fn legacy(format: PixelFormat) -> Self {
        Self { format, space: None }
    }
    pub fn new(format: PixelFormat, icc: Option<&[u8]>) -> Self {
        let mut result = Self::legacy(format);
        let Some(raw) = icc else { return result };
        let expected = match format.mode {
            ColorMode::Rgb => ColorSpace::Rgb,
            ColorMode::Cmyk => ColorSpace::Cmyk,
            ColorMode::Grayscale => ColorSpace::Gray,
            ColorMode::Lab => ColorSpace::Lab,
            _ => return result,
        };
        static SRGB: OnceLock<Arc<Vec<u8>>> = OnceLock::new();
        if format.mode == ColorMode::Rgb && raw == SRGB.get_or_init(|| Builtin::Srgb.profile().to_bytes()).as_slice() {
            return result;
        }
        let mut h = DefaultHasher::new();
        raw.hash(&mut h);
        let hash = h.finish();
        if let Ok(cache) = CACHE.lock()
            && let Some(space) = cache.iter().find(|s| s.hash == hash && s.mode == format.mode && s.raw == raw)
        {
            result.space = Some(space.clone());
            return result;
        }
        let Ok(profile) = Profile::parse(raw) else { return result };
        if profile.color_space != expected {
            return result;
        }
        let (Ok(to_srgb), Ok(from_srgb)) = (
            Transform::new(&profile, Builtin::Srgb.profile(), Intent::RelativeColorimetric, true),
            Transform::new(Builtin::Srgb.profile(), &profile, Intent::RelativeColorimetric, true),
        ) else {
            return result;
        };
        let space = Arc::new(Space { hash, mode: format.mode, raw: raw.to_vec(), to_srgb, from_srgb });
        if raw.len() <= CACHE_SOURCE_BYTES
            && let Ok(mut cache) = CACHE.lock()
        {
            if let Some(existing) = cache.iter().find(|s| s.hash == hash && s.mode == format.mode && s.raw == raw) {
                result.space = Some(existing.clone());
                return result;
            }
            while !cache.is_empty()
                && (cache.len() >= CACHE_ENTRIES || cache.iter().map(|s| s.raw.len()).sum::<usize>().saturating_add(raw.len()) > CACHE_SOURCE_BYTES)
            {
                cache.remove(0);
            }
            cache.push(space.clone());
        }
        result.space = Some(space);
        result
    }
    /// Intrinsic glyph palettes and SVG pixels are sRGB, then encoded into the document space.
    pub fn native(&self, rgb: [f32; 3]) -> Vec<f32> {
        if let Some(space) = &self.space {
            let mut out = vec![0.; self.format.mode.color_channels()];
            space.from_srgb.eval_fast(&rgb, &mut out);
            out
        } else {
            imagenor_raster::from_rgba(&PixelFormat { alpha: false, ..self.format }, [rgb[0], rgb[1], rgb[2], 1.])
        }
    }
    /// Native inks are retained exactly. The paired sRGB value is for a glyph's context-fill.
    pub fn foreground(&self, color: &Color) -> (Vec<f32>, [f32; 3]) {
        let native = if color.mode == self.format.mode { color.c[..self.format.mode.color_channels()].to_vec() } else { self.native(color.to_rgb()) };
        let rgb = if let Some(space) = &self.space {
            let mut rgb = [0.; 3];
            space.to_srgb.eval_fast(&native, &mut rgb);
            rgb
        } else {
            color.to_rgb()
        };
        (native, rgb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imagenor_color::SampleType;
    #[test]
    fn intrinsic_palette_converts_to_p3_and_profiles_do_not_alias() {
        let raw = Builtin::DisplayP3.profile().to_bytes();
        let context = Context::new(PixelFormat::RGBA32F, Some(&raw));
        let input = [0.9, 0.2, 0.1];
        let actual = context.native(input);
        let serialized_profile = Profile::parse(&raw).unwrap();
        let t = Transform::new(Builtin::Srgb.profile(), &serialized_profile, Intent::RelativeColorimetric, true).unwrap();
        let mut expected = [0.; 3];
        t.eval_fast(&input, &mut expected);
        assert!(actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6));
        assert!((actual[0] - input[0]).abs() > 0.01);
        assert_eq!(Context::new(PixelFormat::RGBA32F, Some(&Builtin::Srgb.profile().to_bytes())).native(input), input);
        assert_eq!(Context::new(PixelFormat::RGBA32F, Some(b"invalid ICC")).native(input), input);
        assert_eq!(Context::new(PixelFormat::RGBA32F, Some(&Builtin::CoatedCmyk.profile().to_bytes())).native(input), input);
    }
    #[test]
    fn native_foreground_inks_survive_every_depth() {
        for sample in SampleType::ALL {
            for (mode, builtin, c) in [(ColorMode::Rgb, Builtin::DisplayP3, [0.8, 0.2, 0.1, 0.]), (ColorMode::Cmyk, Builtin::CoatedCmyk, [0.15, 0.3, 0.4, 0.7])]
            {
                let context = Context::new(PixelFormat::new(mode, sample, true), Some(&builtin.profile().to_bytes()));
                let (ink, preview) = context.foreground(&Color { mode, c, alpha: 0.4 });
                assert_eq!(ink, c[..mode.color_channels()]);
                assert!(preview.iter().all(|v| v.is_finite()));
            }
        }
    }
}
