//! Named PDF Separation plates, adapted from upstream #10384.
use super::*;
use imagenor_color::Color;
use imagenor_doc::AlphaChannel;
use imagenor_geom::Rect;
use std::collections::BTreeSet;

pub(super) struct SpotPlate {
    pub(super) name: String,
    pub(super) cmyk: [f32; 4],
    pub(super) lab: [f32; 3],
    pub(super) srgb: [f32; 3],
    pub(super) solidity: f32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) data: Vec<u8>,
}

pub(super) fn pdf_name(s: &str) -> String {
    let mut out = String::from("/");
    for b in s.bytes() {
        if (0x21..=0x7e).contains(&b) && !matches!(b, b'#' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("#{b:02X}"));
        }
    }
    if out.len() == 1 {
        out.push_str("Spot");
    }
    out
}

pub(super) fn plate_channels(doc: &Document) -> impl Iterator<Item = &AlphaChannel> {
    doc.channels.iter().filter(move |c| doc.mode == ColorMode::Multichannel || c.spot.is_some())
}

pub(super) fn validate_channels(doc: &Document) -> Result<usize, IoError> {
    let mut names = BTreeSet::new();
    for ch in plate_channels(doc) {
        if names.len() >= 56 {
            return Err(IoError::Unsupported("PDF supports at most 56 ink plates".into()));
        }
        if ch.name.len() > 16_384 || ch.name.chars().any(|c| (c < ' ' && !matches!(c, '\t' | '\n' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}')) {
            return Err(IoError::Unsupported("PDF ink names must be valid XML text and at most 16384 UTF-8 bytes".into()));
        }
        let name = pdf_name(&ch.name);
        if matches!(name.as_str(), "/All" | "/None") || !names.insert(name) {
            return Err(IoError::Unsupported("PDF ink names must be distinct and cannot be All or None; rename the channels before saving".into()));
        }
        let (ink, solidity) = ch.spot.unwrap_or((Color::BLACK, 0.0));
        if !ink.c.iter().all(|v| v.is_finite()) || !ink.alpha.is_finite() || !solidity.is_finite() {
            return Err(IoError::Unsupported("PDF ink colours and solidity must be finite".into()));
        }
    }
    Ok(names.len())
}

pub(super) fn plates_of(doc: &Document, rect: Rect) -> Result<Vec<SpotPlate>, IoError> {
    let space = imagenor_compose::cmyk_space(doc);
    imagenor_color::convert::with_cmyk_space(space.as_ref(), || {
        plate_channels(doc)
            .map(|ch| {
                let (ink, alpha_type) = ch.spot.map_or((Color::BLACK, true), |(ink, _)| (ink, false));
                let n = ch.surface.channels().max(1);
                let pixels =
                    (rect.width() as usize).checked_mul(rect.height() as usize).ok_or_else(|| IoError::Unsupported("PDF plate size overflows".into()))?;
                let mut data = crate::flat::try_buffer(pixels, 1)?;
                // Read a tile-row at a time instead of retaining a full floating-point plate.
                let mut y = rect.y0;
                while y < rect.y1 {
                    let band = Rect::new(rect.x0, y, rect.x1, y.saturating_add(imagenor_geom::TILE_SIZE).min(rect.y1));
                    let values = ch.surface.read_region(band);
                    data.extend(values.chunks(n).map(|px| px.first().copied().unwrap_or(0.0)).map(|v| {
                        let density = if alpha_type { 1.0 - v } else { v };
                        (density.clamp(0.0, 1.0) * 255.0).round() as u8
                    }));
                    y = band.y1;
                }
                let srgb = ink.to_rgb();
                // Lab alternates are device independent; preserve them without an RGB gamut round trip.
                let lab = if ink.mode == ColorMode::Lab {
                    [ink.c[0] * 100.0, ink.c[1] * 255.0 - 128.0, ink.c[2] * 255.0 - 128.0]
                } else {
                    imagenor_color::convert::srgb_to_lab(srgb)
                };
                let cmyk = ink.in_mode(ColorMode::Cmyk).c;
                if !srgb.iter().chain(lab.iter()).chain(cmyk.iter()).all(|v| v.is_finite()) {
                    return Err(IoError::Unsupported("PDF ink colour conversion produced non-finite components".into()));
                }
                Ok(SpotPlate {
                    name: if ch.name.is_empty() { "Spot".into() } else { ch.name.clone() },
                    cmyk,
                    lab,
                    srgb,
                    solidity: ch.spot.map_or(0.0, |(_, s)| s.clamp(0.0, 1.0)),
                    width: rect.width(),
                    height: rect.height(),
                    data,
                })
            })
            .collect()
    })
}

/// `s` as XML character data.
fn xml_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\r' => o.push_str("&#13;"),
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}

/// The RDF namespace every XMP packet's `rdf:RDF` element is in.
const RDF_NS: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// Where a description joins an XMP packet's RDF element, found as XML rather than by its
/// spelling, so the prefix the packet binds to RDF, whitespace in its end tag and markup in
/// comments make no difference: the byte offset of the element's end tag (`closed` false), or of
/// the `/>` of a self-closing element (`closed` true) together with its qualified name, so the
/// caller can expand it. None when the packet does not parse or has no RDF element.
pub(super) fn rdf_insertion(xmp: &str) -> Option<(usize, Option<&str>)> {
    // roxmltree does not take a byte order mark ahead of the prolog; offsets below are into `xmp`.
    let bom = xmp.strip_prefix('\u{feff}').map_or(0, |_| '\u{feff}'.len_utf8());
    let body = xmp.get(bom..)?;
    let doc = roxmltree::Document::parse_with_options(body, roxmltree::ParsingOptions { nodes_limit: 100_000, ..Default::default() }).ok()?;
    let rdf = doc.descendants().find(|n| n.is_element() && n.tag_name().namespace() == Some(RDF_NS) && n.tag_name().name() == "RDF")?;
    let range = rdf.range();
    let text = body.get(range.clone())?;
    if let Some(open) = text.strip_suffix("/>") {
        // `<r:RDF …/>`: the qualified name follows the `<`, up to whitespace or the `/`.
        let name = open.get(1..)?;
        let end = name.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(name.len());
        return Some((bom + range.end - 2, Some(name.get(..end)?)));
    }
    // The end tag is the last thing in the element's own range.
    Some((bom + range.start + text.rfind("</")?, None))
}

/// The XMP namespace of the spot-plate description.
pub const SPOT_PLATES_NS: &str = "http://ns.getartcraft.com/photocraft/spot-plates/1.0/";

/// The XMP packet of a spot-plate PDF: the document's own packet (`doc_xmp`, if any) with one
/// `rdf:Description` added under [`SPOT_PLATES_NS`] that lists the plates in painting order, so a
/// converter can rebuild each spot channel with its real ink colour, which the Separation
/// colour space's CMYK alternate cannot carry:
///
/// ```xml
/// <rdf:Description rdf:about="" xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
///                  xmlns:pcsp="http://ns.getartcraft.com/photocraft/spot-plates/1.0/">
///  <pcsp:plates>
///   <rdf:Seq>
///    <rdf:li rdf:parseType="Resource">
///     <pcsp:index>0</pcsp:index>                 <!-- 0-based, the order the plates are painted -->
///     <pcsp:name>Underbase White</pcsp:name>     <!-- the Separation colorant name, as the channel is named -->
///     <pcsp:labL>100.00</pcsp:labL>              <!-- ink colour, CIE L*a*b*, D50 -->
///     <pcsp:labA>0.00</pcsp:labA>
///     <pcsp:labB>0.00</pcsp:labB>
///     <pcsp:srgb>#FFFFFF</pcsp:srgb>             <!-- the same colour as encoded sRGB, for convenience -->
///     <pcsp:solidity>100</pcsp:solidity>         <!-- 0–100, Photoshop's Spot Channel Options › Solidity -->
///    </rdf:li>
///   </rdf:Seq>
///  </pcsp:plates>
/// </rdf:Description>
/// ```
///
/// An alpha-type channel of a Multichannel document lists as black with solidity 0. The plates
/// are the document's, the same on every page of an artboard export.
pub(super) fn plates_xmp(doc_xmp: Option<&str>, plates: &[SpotPlate]) -> String {
    // The description binds `rdf` itself: the packet it joins may bind another prefix to RDF.
    let mut d = format!("  <rdf:Description rdf:about=\"\" xmlns:rdf=\"{RDF_NS}\" xmlns:pcsp=\"{SPOT_PLATES_NS}\">\n   <pcsp:plates>\n    <rdf:Seq>\n");
    // Two decimals, never "-0.00".
    let two = |v: f32| {
        let v = (v * 100.0).round() / 100.0;
        if v == 0.0 { 0.0 } else { v }
    };
    for (i, p) in plates.iter().enumerate() {
        let hex = p.srgb.map(|v| format!("{:02X}", (v.clamp(0.0, 1.0) * 255.0).round() as u8)).concat();
        d.push_str(&format!(
            "     <rdf:li rdf:parseType=\"Resource\">\n      <pcsp:index>{i}</pcsp:index>\n      <pcsp:name>{}</pcsp:name>\n      <pcsp:labL>{:.2}</pcsp:labL>\n      <pcsp:labA>{:.2}</pcsp:labA>\n      <pcsp:labB>{:.2}</pcsp:labB>\n      <pcsp:srgb>#{hex}</pcsp:srgb>\n      <pcsp:solidity>{}</pcsp:solidity>\n     </rdf:li>\n",
            xml_text(&p.name),
            two(p.lab[0]),
            two(p.lab[1]),
            two(p.lab[2]),
            (p.solidity * 100.0).round() as u32
        ));
    }
    d.push_str("    </rdf:Seq>\n   </pcsp:plates>\n  </rdf:Description>\n");
    // Into the document's packet when it has one, inside its RDF element; else a packet of its
    // own. A packet that does not parse or has no RDF element has nowhere for the description to
    // go and is kept as it is rather than replaced; so is one whose insertion offset falls off a
    // char boundary, which the parser never yields but a document-supplied packet must not panic.
    if let Some(xmp) = doc_xmp {
        let Some((at, self_closing)) = rdf_insertion(xmp) else {
            return xmp.to_owned();
        };
        // A self-closing element's tail skips its `/>`.
        let tail_at = if self_closing.is_some() { at + 2 } else { at };
        let (Some(head), Some(tail)) = (xmp.get(..at), xmp.get(tail_at..)) else {
            return xmp.to_owned();
        };
        let mut out = String::with_capacity(xmp.len() + d.len() + 16);
        out.push_str(head);
        match self_closing {
            // `<r:RDF …/>` becomes `<r:RDF …>` + the description + `</r:RDF>`.
            Some(name) => {
                out.push_str(">\n");
                out.push_str(&d);
                out.push_str(" </");
                out.push_str(name);
                out.push('>');
            }
            None => out.push_str(&d),
        }
        out.push_str(tail);
        return out;
    }
    format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n <rdf:RDF xmlns:rdf=\"{RDF_NS}\">\n{d} </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>"
    )
}
