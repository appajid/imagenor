//! PDF/X-1a:2001 output, adapted from upstream #8086.
use super::*;
/// The PDF Options a save asks for (File › Save As › PDF): a plain PDF, or PDF/X-1a:2001 for
/// print.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PdfOptions {
    /// `Some` writes PDF/X-1a:2001 (ISO 15930-1), as Photoshop's "[PDF/X-1a:2001]" preset.
    pub x1a: Option<PdfX1a>,
}

/// PDF/X-1a:2001: CMYK (or gray) device colour for one output condition, described by an
/// embedded ICC v2 output profile, with the trim and bleed boxes a printer imposes by. Colour
/// that isn't already in that condition is converted to it, as Photoshop's Output › Convert to
/// Destination does; a CMYK document already in it keeps its numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct PdfX1a {
    /// The CMYK output profile (ICC version 2: PDF/X-1a:2001 is PDF 1.3, which predates v4).
    pub profile: std::sync::Arc<Vec<u8>>,
    /// The profile the document's colour is in, when it is converted to [`Self::profile`]. `None`
    /// keeps a CMYK or gray document's numbers; an RGB document is then read as sRGB.
    pub source: Option<std::sync::Arc<Vec<u8>>>,
    pub intent: imagenor_cms::Intent,
    pub bpc: bool,
    /// The bleed already inside the document, in points: the trim box sits this far inside the
    /// page on every side.
    pub bleed_pt: f64,
}

/// Custom condition: a freeform description alone cannot establish a registered press characterization.
pub fn output_condition_id(_description: &str) -> &'static str {
    "Custom"
}

/// `D:YYYYMMDDHHmmSS+00'00'` for `secs` after the Unix epoch (UTC).
pub(super) fn pdf_date(secs: u64) -> String {
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Howard Hinnant's civil_from_days.
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("D:{year:04}{month:02}{day:02}{:02}{:02}{:02}+00'00'", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// 32 hex digits from `data` and `salt` (two FNV-1a passes), for the trailer's file `/ID`.
pub(super) fn file_id(data: &[u8], salt: u64) -> String {
    let fnv = |seed: u64| data.iter().fold(seed ^ salt, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    format!("{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325), fnv(0x8422_2325_cbf2_9ce4))
}

pub(super) struct XPage<'a> {
    pub profile: &'a [u8],
    pub condition: &'a str,
    pub title: &'a str,
    pub trim: (f64, f64, f64, f64),
    pub date: String,
    pub id: String,
}

pub(super) fn export(doc: &Document, opts: &crate::ExportOptions, x: &PdfX1a) -> Result<ExportResult, IoError> {
    use imagenor_cms::{Builtin, ColorSpace, Profile, Transform};
    let bad = |m: String| IoError::Unsupported(m);
    let dst = Profile::parse(&x.profile).map_err(|e| bad(format!("PDF/X-1a output profile: {e}")))?;
    if dst.color_space != ColorSpace::Cmyk || dst.version.0 != 2 || dst.class != imagenor_cms::ProfileClass::Output {
        return Err(bad("PDF/X-1a:2001 needs an ICC version 2 CMYK output profile".into()));
    }
    let (w, h) = (doc.size.width, doc.size.height);
    let wi = i32::try_from(w).map_err(|_| bad("PDF width exceeds coordinate range".into()))?;
    let hi = i32::try_from(h).map_err(|_| bad("PDF height exceeds coordinate range".into()))?;
    if w == 0 || h == 0 {
        return Err(bad("PDF needs non-zero width and height".into()));
    }
    let dpi = f64::from(doc.resolution_dpi);
    if !dpi.is_finite() || dpi <= 0.0 {
        return Err(bad("PDF needs a finite positive resolution".into()));
    }
    let (pw, ph) = (f64::from(w) * 72.0 / dpi, f64::from(h) * 72.0 / dpi);
    let b = x.bleed_pt;
    if !b.is_finite() || b < 0.0 || 2.0 * b >= pw.min(ph) {
        return Err(bad("PDF/X-1a bleed leaves no valid trim area".into()));
    }
    let count = if opts.pdf_spot_plates { spot::validate_channels(doc)? } else { 0 };
    let src_channels = match doc.mode {
        ColorMode::Rgb => 3,
        ColorMode::Grayscale => 1,
        ColorMode::Cmyk => 4,
        ColorMode::Multichannel if count > 0 => 0,
        _ => return Err(bad("PDF/X-1a supports RGB, Gray, CMYK and named Multichannel plates; convert the document first".into())),
    };
    let convert = src_channels > 0 && (x.source.is_some() || doc.mode == ColorMode::Rgb);
    let channels = if convert { 4 } else { src_channels };
    let pixels = u64::from(w) * u64::from(h);
    if pixels.saturating_mul((channels + count) as u64) > 1 << 30 {
        return Err(bad("PDF images and plates exceed the 1 GiB export budget".into()));
    }
    let src = if convert {
        Some(match &x.source {
            Some(bytes) => Profile::parse(bytes).map_err(|e| bad(format!("PDF/X-1a source profile: {e}")))?,
            None => Builtin::Srgb.profile().clone(),
        })
    } else {
        None
    };
    if let Some(src) = &src {
        let expected = match doc.mode {
            ColorMode::Cmyk => ColorSpace::Cmyk,
            ColorMode::Grayscale => ColorSpace::Gray,
            _ => ColorSpace::Rgb,
        };
        if src.color_space != expected {
            return Err(bad("PDF/X-1a source profile does not match the document mode".into()));
        }
    }
    let transform = src.as_ref().map(|src| Transform::new(src, &dst, x.intent, x.bpc)).transpose().map_err(|e| bad(format!("PDF/X-1a conversion: {e}")))?;
    let tiles = u64::from(w)
        .div_ceil(256)
        .saturating_mul(u64::from(h).div_ceil(256))
        .saturating_mul(256 * 256)
        .saturating_mul(doc.pixel_format().bytes_per_pixel() as u64);
    if tiles > 1 << 30 {
        return Err(bad("PDF flattening exceeds the 1 GiB tile budget".into()));
    }
    let rect = imagenor_geom::Rect::new(0, 0, wi, hi);
    let mut warnings = Vec::new();
    let image = if channels > 0 {
        let fmt = doc.pixel_format();
        let n = fmt.channels().max(1);
        let surface = imagenor_compose::flatten_to_surface(doc, PixelFormat::new(fmt.mode, fmt.sample, true), None);
        let mut data = crate::flat::try_buffer(pixels as usize, channels)?;
        let mut y = 0;
        while y < hi {
            let band = imagenor_geom::Rect::new(0, y, wi, y.saturating_add(imagenor_geom::TILE_SIZE).min(hi));
            let values = surface.read_region(band);
            let mut samples = Vec::new();
            samples.try_reserve_exact(values.len() / n * src_channels).map_err(|e| bad(format!("PDF/X-1a samples: {e}")))?;
            let paper = if doc.mode == ColorMode::Cmyk { 0.0 } else { 1.0 };
            for px in values.chunks(n) {
                let a = px.last().copied().unwrap_or(1.0).clamp(0.0, 1.0);
                samples.extend(px.iter().take(src_channels).map(|v| v * a + paper * (1.0 - a)));
            }
            if let Some(t) = &transform {
                let len = samples.len() / src_channels * 4;
                let mut ink = Vec::new();
                ink.try_reserve_exact(len).map_err(|e| bad(format!("PDF/X-1a conversion buffer: {e}")))?;
                ink.resize(len, 0.0);
                t.convert_f32(&samples, src_channels, &mut ink, 4, false);
                if doc.mode != ColorMode::Cmyk {
                    for (p, q) in samples.chunks_exact(src_channels).zip(ink.as_chunks_mut::<4>().0) {
                        if p.iter().all(|v| *v >= 1.0) {
                            q.fill(0.0);
                        }
                    }
                }
                data.extend(ink.into_iter().map(to8));
            } else {
                data.extend(samples.into_iter().map(to8));
            }
            y = band.y1;
        }
        warnings.push("PDF was saved flattened: editable layers and transparency are not preserved".into());
        Some(PrintImage { width: w, height: h, channels, data, icc: None })
    } else {
        None
    };
    // Preserve named plates and characterize their device-CMYK alternates by the output intent.
    let mut plates = if opts.pdf_spot_plates { spot::plates_of(doc, rect)? } else { Vec::new() };
    if !plates.is_empty() {
        let lab = Builtin::LabD50.profile();
        let t = Transform::new(lab, &dst, x.intent, x.bpc).map_err(|e| bad(format!("PDF/X-1a spot alternate: {e}")))?;
        for p in &mut plates {
            let sample = [p.lab[0] / 100.0, (p.lab[1] + 128.0) / 255.0, (p.lab[2] + 128.0) / 255.0];
            t.convert_f32(&sample, 3, &mut p.cmyk, 4, false);
        }
        warnings.push("PDF spot plates need an overprint-aware viewer or separating RIP".into());
    }
    if !doc.metadata.text.is_empty() || doc.metadata.xmp.is_some() {
        warnings.push("PDF/X-1a omits document metadata packets".into());
    }
    if let Some(src) = src {
        warnings.push(format!("PDF/X-1a: colour converted from {} to {}", src.description, dst.description));
    }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let xp = XPage {
        profile: &x.profile,
        condition: &dst.description,
        title: &doc.name,
        trim: (b, b, pw - b, ph - b),
        date: pdf_date(secs),
        id: file_id(image.as_ref().map_or(&[], |i| i.data.as_slice()), secs),
    };
    let bytes = write_pdf(PdfPage {
        paper: (pw, ph),
        rect: (0.0, 0.0, pw, ph),
        image: image.as_ref(),
        marks: Marks::default(),
        description: None,
        label: None,
        plates: &plates,
        xmp: None,
        x1a: Some(&xp),
    })?;
    Ok(ExportResult { bytes, warnings })
}
fn to8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}
