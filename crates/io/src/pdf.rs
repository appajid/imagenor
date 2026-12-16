//! The PDF writer (ISO 32000-1 basics): one raster page per file.
//!
//! A small, self-contained writer used by two paths: File › Save a Copy / Save As › PDF (#3401)
//! through [`export`], and File › Print through [`print_pdf`] (called by the engine, which adds
//! paper geometry, printer marks and labels around the image). One page holds a
//! Flate-compressed image XObject, optional printer marks as vector operators and optional
//! Helvetica text; an embedded ICC profile rides in an ICCBased colour space. Multi-page PDF,
//! layer-preserving PDF and PDF import stay open (FILE-215-10).

mod spot;
mod x1a;
pub use spot::SPOT_PLATES_NS;
pub use x1a::{PdfOptions, PdfX1a, output_condition_id};

use std::io::Write as _;

use imagenor_color::{ColorMode, PixelFormat};
use imagenor_doc::Document;

use crate::{ExportResult, IoError};

/// The image placed on a page: 8-bit interleaved samples, 1 (gray), 3 (RGB) or 4 (CMYK,
/// 1 = full ink), with the profile it was authored in if any.
pub struct PrintImage {
    pub width: u32,
    pub height: u32,
    pub channels: usize,
    pub data: Vec<u8>,
    pub icc: Option<Vec<u8>>,
}

/// Printer marks around the image.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Marks {
    pub corner_crop: bool,
    pub center_crop: bool,
    pub registration: bool,
}

/// One page: paper (pt), image box (pt, origin bottom-left), marks and texts.
pub struct PrintPage {
    pub paper: (f64, f64),
    pub image: PrintImage,
    pub rect: (f64, f64, f64, f64),
    pub marks: Marks,
    pub description: Option<String>,
    pub label: Option<String>,
}

fn pdf_string(s: &str) -> String {
    let mut o = String::from("(");
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            c if c.is_ascii() && !c.is_ascii_control() => o.push(c),
            _ => o.push('?'),
        }
    }
    o.push(')');
    o
}

fn deflate(data: &[u8]) -> Result<Vec<u8>, IoError> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(data).map_err(|e| IoError::Unsupported(format!("PDF compression failed: {e}")))?;
    encoder.finish().map_err(|e| IoError::Unsupported(format!("PDF compression failed: {e}")))
}

/// Vector marks around `(x, y, w, h)`.
fn marks_ops(m: Marks, (x, y, w, h): (f64, f64, f64, f64)) -> String {
    let mut s = String::from("q 0 G 0.3 w\n");
    let (gap, len) = (6.0, 18.0);
    let line = |s: &mut String, x0: f64, y0: f64, x1: f64, y1: f64| s.push_str(&format!("{x0:.2} {y0:.2} m {x1:.2} {y1:.2} l S\n"));
    if m.corner_crop {
        for (cx, cy, dx, dy) in [(x, y, -1.0, -1.0), (x + w, y, 1.0, -1.0), (x, y + h, -1.0, 1.0), (x + w, y + h, 1.0, 1.0)] {
            line(&mut s, cx + dx * gap, cy, cx + dx * (gap + len), cy);
            line(&mut s, cx, cy + dy * gap, cx, cy + dy * (gap + len));
        }
    }
    if m.center_crop {
        let (mx, my) = (x + w / 2.0, y + h / 2.0);
        line(&mut s, mx, y - gap, mx, y - gap - len);
        line(&mut s, mx, y + h + gap, mx, y + h + gap + len);
        line(&mut s, x - gap, my, x - gap - len, my);
        line(&mut s, x + w + gap, my, x + w + gap + len, my);
    }
    if m.registration {
        let r = 5.0;
        let off = gap + len / 2.0;
        for (cx, cy) in [(x + w / 2.0, y - off), (x + w / 2.0, y + h + off), (x - off, y + h / 2.0), (x + w + off, y + h / 2.0)] {
            // Circle (four Béziers) plus crosshair.
            let k = 0.5523 * r;
            s.push_str(&format!(
                "{:.2} {cy:.2} m {:.2} {:.2} {:.2} {:.2} {cx:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {cy:.2} c {:.2} {:.2} {:.2} {:.2} {cx:.2} {:.2} c {:.2} {:.2} {:.2} {:.2} {:.2} {cy:.2} c S\n",
                cx + r, cx + r, cy + k, cx + k, cy + r, cy + r, cx - k, cy + r, cx - r, cy + k, cx - r, cx - r, cy - k, cx - k, cy - r, cy - r, cx + k, cy - r, cx + r, cy - k, cx + r
            ));
            line(&mut s, cx - r * 1.6, cy, cx + r * 1.6, cy);
            line(&mut s, cx, cy - r * 1.6, cx, cy + r * 1.6);
        }
    }
    s.push_str("Q\n");
    s
}

/// A one-page PDF for the existing printing API. File export adds plates separately.
pub fn print_pdf(page: &PrintPage) -> Vec<u8> {
    write_pdf(PdfPage {
        paper: page.paper,
        rect: page.rect,
        image: Some(&page.image),
        marks: page.marks,
        description: page.description.as_deref(),
        label: page.label.as_deref(),
        plates: &[],
        xmp: None,
        x1a: None,
    })
    .unwrap_or_default()
}

struct PdfPage<'a> {
    paper: (f64, f64),
    rect: (f64, f64, f64, f64),
    image: Option<&'a PrintImage>,
    marks: Marks,
    description: Option<&'a str>,
    label: Option<&'a str>,
    plates: &'a [spot::SpotPlate],
    xmp: Option<&'a str>,
    x1a: Option<&'a x1a::XPage<'a>>,
}

fn stream_body(dictionary: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = format!("<< {dictionary} /Length {} >>\nstream\n", bytes.len()).into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\nendstream");
    body
}

fn image_object(width: u32, height: u32, space: &str, data: &[u8]) -> Result<Vec<u8>, IoError> {
    let compressed = deflate(data)?;
    Ok(stream_body(
        &format!("/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace {space} /BitsPerComponent 8 /Filter /FlateDecode"),
        &compressed,
    ))
}

fn write_pdf(page: PdfPage<'_>) -> Result<Vec<u8>, IoError> {
    let (pw, ph) = page.paper;
    let (x, y, w, h) = page.rect;
    if ![pw, ph, x, y, w, h].iter().all(|v| v.is_finite()) || pw <= 0.0 || ph <= 0.0 || w <= 0.0 || h <= 0.0 {
        return Err(IoError::Unsupported("PDF page geometry must be finite and positive".into()));
    }
    // 1 catalog, 2 page tree, 3 page, 4 contents; optional image, plates, font, ICC, overprint, XMP.
    let first_plate = 5usize + usize::from(page.image.is_some());
    let font_obj = first_plate.checked_add(page.plates.len()).ok_or_else(|| IoError::Unsupported("too many PDF objects".into()))?;
    let icc = page.image.filter(|_| page.x1a.is_none()).and_then(|i| i.icc.as_ref().map(|icc| (icc, i.channels)));
    let icc_obj = icc.map(|_| font_obj + 1);
    let gs_obj = (!page.plates.is_empty()).then_some(font_obj + 1 + usize::from(icc.is_some()));
    let xmp_obj = page.xmp.map(|_| font_obj + 1 + usize::from(icc.is_some()) + usize::from(gs_obj.is_some()));
    let output_obj = page.x1a.map(|_| font_obj + 1 + usize::from(icc.is_some()) + usize::from(gs_obj.is_some()) + usize::from(xmp_obj.is_some()));
    let info_obj = output_obj.map(|o| o + 1);
    let mut out: Vec<u8> = if page.x1a.is_some() { b"%PDF-1.3\n%\xe2\xe3\xcf\xd3\n".to_vec() } else { b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec() };
    let mut offsets = Vec::new();
    let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    let metadata = xmp_obj.map(|o| format!(" /Metadata {o} 0 R")).unwrap_or_default();
    let intent = match (page.x1a, output_obj) {
        (Some(xp), Some(o)) => format!(
            " /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier (Custom) /OutputCondition {} /Info {} /DestOutputProfile {o} 0 R >>]",
            pdf_string(xp.condition),
            pdf_string(xp.condition)
        ),
        _ => String::new(),
    };
    obj(&mut out, format!("<< /Type /Catalog /Pages 2 0 R{metadata}{intent} >>").as_bytes());
    obj(&mut out, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    let mut objects = if page.image.is_some() { "/Im0 5 0 R ".into() } else { String::new() };
    for k in 0..page.plates.len() {
        objects.push_str(&format!("/Sp{k} {} 0 R ", first_plate + k));
    }
    let gs = gs_obj.map(|o| format!(" /ExtGState << /GS0 {o} 0 R >>")).unwrap_or_default();
    let boxes = page
        .x1a
        .map(|xp| {
            let (a, b, c, d) = xp.trim;
            format!(" /BleedBox [0 0 {pw:.2} {ph:.2}] /TrimBox [{a:.2} {b:.2} {c:.2} {d:.2}]")
        })
        .unwrap_or_default();
    let font = if page.x1a.is_none() { format!(" /Font << /F1 {font_obj} 0 R >>") } else { String::new() };
    obj(
        &mut out,
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}]{boxes} /Resources << /XObject << {objects}>> {font}{gs} >> /Contents 4 0 R >>")
            .as_bytes(),
    );
    let mut content = format!("q 1 g 0 0 {pw:.2} {ph:.2} re f Q\n");
    if page.image.is_some() {
        content.push_str(&format!("q {w:.3} 0 0 {h:.3} {x:.3} {y:.3} cm /Im0 Do Q\n"));
    }
    for k in 0..page.plates.len() {
        content.push_str(&format!("q /GS0 gs {w:.3} 0 0 {h:.3} {x:.3} {y:.3} cm /Sp{k} Do Q\n"));
    }
    content.push_str(&marks_ops(page.marks, page.rect));
    let pad = if page.marks.corner_crop || page.marks.center_crop || page.marks.registration { 30.0 } else { 6.0 };
    if let Some(label) = page.label.filter(|s| !s.is_empty()) {
        content.push_str(&format!("BT /F1 8 Tf 0 g {x:.2} {:.2} Td {} Tj ET\n", y + h + pad, pdf_string(label)));
    }
    if let Some(description) = page.description.filter(|s| !s.is_empty()) {
        content.push_str(&format!("BT /F1 8 Tf 0 g {x:.2} {:.2} Td {} Tj ET\n", y - pad - 8.0, pdf_string(description)));
    }
    obj(&mut out, &stream_body("/Filter /FlateDecode", &deflate(content.as_bytes())?));
    if let Some(img) = page.image {
        let device = match img.channels {
            1 => "/DeviceGray",
            4 => "/DeviceCMYK",
            _ => "/DeviceRGB",
        };
        let space = icc_obj.map(|o| format!("[/ICCBased {o} 0 R]")).unwrap_or_else(|| device.into());
        obj(&mut out, &image_object(img.width, img.height, &space, &img.data)?);
    }
    for p in page.plates {
        let cmyk = p.cmyk.map(|v| format!("{:.6}", v.clamp(0.0, 1.0))).join(" ");
        let space = format!("[/Separation {} /DeviceCMYK << /FunctionType 2 /Domain [0 1] /C0 [0 0 0 0] /C1 [{cmyk}] /N 1 >>]", spot::pdf_name(&p.name));
        obj(&mut out, &image_object(p.width, p.height, &space, &p.data)?);
    }
    if page.x1a.is_some() {
        obj(&mut out, b"null");
    } else {
        obj(&mut out, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
    }
    if let Some((profile, channels)) = icc {
        let device = match channels {
            1 => "/DeviceGray",
            4 => "/DeviceCMYK",
            _ => "/DeviceRGB",
        };
        obj(&mut out, &stream_body(&format!("/N {channels} /Alternate {device} /Filter /FlateDecode"), &deflate(profile)?));
    }
    if gs_obj.is_some() {
        obj(&mut out, b"<< /Type /ExtGState /OP true /op true /OPM 1 >>");
    }
    if let Some(xmp) = page.xmp {
        obj(&mut out, &stream_body("/Type /Metadata /Subtype /XML", xmp.as_bytes()));
    }
    if let Some(xp) = page.x1a {
        obj(&mut out, &stream_body("/N 4 /Filter /FlateDecode", &deflate(xp.profile)?));
        obj(&mut out, format!("<< /Title {} /Creator (Imagenor) /Producer (Imagenor) /CreationDate {} /ModDate {} /Trapped /False /GTS_PDFXVersion (PDF/X-1:2001) /GTS_PDFXConformance (PDF/X-1a:2001) >>", pdf_string(xp.title),pdf_string(&xp.date),pdf_string(&xp.date)).as_bytes());
    }
    let extra = match (page.x1a, info_obj) {
        (Some(xp), Some(o)) => format!(" /Info {o} 0 R /ID [<{}> <{}>]", xp.id, xp.id),
        _ => String::new(),
    };
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for offset in &offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R{extra} >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    Ok(out)
}

/// One flattened page with named spot plates by default; Multichannel saves its plates alone.
pub fn export(doc: &Document) -> Result<ExportResult, IoError> {
    export_with_icc(doc, true)
}

/// Profile tagging does not change the profile used to composite the image or separate ink colours.
pub(crate) fn export_with_icc(doc: &Document, embed_icc: bool) -> Result<ExportResult, IoError> {
    export_with_options(doc, &crate::ExportOptions { encode: imagenor_codecs::EncodeOptions { embed_icc, ..Default::default() }, ..Default::default() })
}

pub(crate) fn export_with_options(doc: &Document, opts: &crate::ExportOptions) -> Result<ExportResult, IoError> {
    if let Some(x) = &opts.pdf.x1a {
        return x1a::export(doc, opts, x);
    }
    let (w, h) = (doc.size.width, doc.size.height);
    let (wi, hi) = (
        i32::try_from(w).map_err(|_| IoError::Unsupported("PDF width exceeds coordinate range".into()))?,
        i32::try_from(h).map_err(|_| IoError::Unsupported("PDF height exceeds coordinate range".into()))?,
    );
    if w == 0 || h == 0 {
        return Err(IoError::Unsupported("PDF needs a document with non-zero width and height; nothing was written".into()));
    }
    let plates_count = if opts.pdf_spot_plates { spot::validate_channels(doc)? } else { 0 };
    let device = match doc.mode {
        ColorMode::Rgb => Some(3usize),
        ColorMode::Grayscale => Some(1),
        ColorMode::Cmyk => Some(4),
        ColorMode::Multichannel if plates_count > 0 => None,
        ColorMode::Multichannel => return Err(IoError::Unsupported("a Multichannel PDF needs its channels exported as spot plates".into())),
        mode => return Err(IoError::Unsupported(format!("PDF saves RGB, Grayscale, CMYK and Multichannel; convert {mode:?} first (Image > Mode)"))),
    };
    let pixels = u64::from(w) * u64::from(h);
    let retained = pixels.checked_mul((device.unwrap_or(0) + plates_count) as u64).ok_or_else(|| IoError::Unsupported("PDF size overflows".into()))?;
    if retained > 1 << 30 {
        return Err(IoError::Unsupported("PDF images and plates exceed the 1 GiB export budget".into()));
    }
    let canvas = imagenor_geom::Rect::new(0, 0, wi, hi);
    let image = if let Some(device) = device {
        let fmt = doc.pixel_format();
        let n = fmt.channels().max(1);
        let surface = imagenor_compose::flatten_to_surface(doc, PixelFormat::new(fmt.mode, fmt.sample, true), None);
        let paper = if doc.mode == ColorMode::Cmyk { 0.0 } else { 1.0 };
        let mut data = crate::flat::try_buffer(usize::try_from(pixels).map_err(|_| IoError::Unsupported("PDF size overflows".into()))?, device)?;
        let mut y = 0;
        while y < hi {
            let band = imagenor_geom::Rect::new(0, y, wi, y.saturating_add(imagenor_geom::TILE_SIZE).min(hi));
            let values = surface.read_region(band);
            for px in values.chunks(n) {
                let a = px.last().copied().unwrap_or(1.0).clamp(0.0, 1.0);
                data.extend(px.iter().take(device).map(|v| ((v * a + paper * (1.0 - a)).clamp(0.0, 1.0) * 255.0).round() as u8));
            }
            y = band.y1;
        }
        Some(PrintImage { width: w, height: h, channels: device, data, icc: doc.icc_profile.as_ref().filter(|_| opts.encode.embed_icc).map(|p| p.to_vec()) })
    } else {
        None
    };
    let plates = if opts.pdf_spot_plates { spot::plates_of(doc, canvas)? } else { Vec::new() };
    let doc_xmp = if opts.xmp == crate::XmpEmbed::All && opts.encode.embed_metadata { doc.metadata.xmp.as_deref() } else { None };
    let xmp = if plates.is_empty() { doc_xmp.map(str::to_owned) } else { Some(spot::plates_xmp(doc_xmp, &plates)) };
    let dpi = f64::from(doc.resolution_dpi.max(1.0));
    let (pw, ph) = (f64::from(w) * 72.0 / dpi, f64::from(h) * 72.0 / dpi);
    let mut warnings = Vec::new();
    if image.is_some() {
        warnings.push("PDF was saved flattened: layers, masks-as-editable and transparency are not preserved (#3401)".into());
    }
    if !doc.metadata.text.is_empty() {
        warnings.push("free-form text metadata is not supported by PDF; it will be dropped".into());
    }
    if !plates.is_empty() {
        warnings.push("PDF spot plates need an overprint-aware viewer or separating RIP; ordinary viewers may show the last plate opaque".into());
        if doc_xmp.is_some_and(|x| spot::rdf_insertion(x).is_none()) {
            warnings.push("document XMP could not accept the spot-plate description; the original packet was preserved".into());
        }
        if plates.iter().any(|p| matches!(p.name.as_str(), "Cyan" | "Magenta" | "Yellow" | "Black")) {
            warnings.push("PDF process colourant names Cyan, Magenta, Yellow and Black map to their process plates in a RIP".into());
        }
    } else if !opts.pdf_spot_plates && doc.channels.iter().any(|c| c.spot.is_some()) {
        warnings.push("PDF spot plates were disabled; spot channels were not written".into());
    }
    let bytes = write_pdf(PdfPage {
        paper: (pw, ph),
        rect: (0.0, 0.0, pw, ph),
        image: image.as_ref(),
        marks: Marks::default(),
        description: None,
        label: None,
        plates: &plates,
        xmp: xmp.as_deref(),
        x1a: None,
    })?;
    Ok(ExportResult { bytes, warnings })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod x1a_tests;
