//! Bounded SVG parsing/rendering for font artwork. External resources never grant file reads.
//! Guard, CSS and draw helpers are adapted from craft-libs (MIT/Apache-2.0); native codecs and
//! ICC transforms handle embedded rasters. See licenses/craft-svg-guards.
pub use resvg::usvg;
mod css;
pub mod draw;
pub mod guard;
pub mod preflight;
pub mod svgz;
use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};
pub fn is_svgz(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b])
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: usize,
    pub depth: usize,
    pub tree_depth: usize,
    pub tree_bytes: u64,
    pub entity_bytes: usize,
    pub refuse_entity_markup: bool,
    pub attributes: usize,
    pub attribute_work: usize,
    pub xml_nodes: u32,
    pub allow_dtd: bool,
    pub embedded_bytes: usize,
    pub embedded_depth: usize,
    pub embedded_raster_pixels: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: 8 << 20,
            depth: 64,
            tree_depth: 64,
            tree_bytes: 256 << 20,
            entity_bytes: guard::MAX_ENTITY_EXPANSION,
            refuse_entity_markup: true,
            attributes: guard::MAX_ATTRIBUTES,
            attribute_work: guard::MAX_ATTRIBUTE_WORK,
            xml_nodes: 200_000,
            allow_dtd: false,
            embedded_bytes: 4 << 20,
            embedded_depth: 2,
            embedded_raster_pixels: 4_000_000,
        }
    }
}
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("SVG: {0}")]
    Parse(String),
    #[error("SVG stylesheet: {0}")]
    Stylesheet(String),
    #[error("SVG reference nesting exceeds {0}")]
    TooDeep(usize),
    #[error("SVG reference expansion exceeds the node allowance")]
    TooManyNodes,
    #[error("SVG expanded metadata exceeds its byte allowance")]
    TooManyBytes,
}
pub fn preflight<'a>(svg: &'a str, limits: &Limits) -> Result<usvg::roxmltree::Document<'a>, Error> {
    let boundary = preflight::Limits {
        bytes: limits.bytes,
        depth: limits.depth,
        entity_bytes: limits.entity_bytes,
        refuse_entity_markup: limits.refuse_entity_markup,
        attributes: limits.attributes,
        attribute_work: limits.attribute_work,
        xml_nodes: limits.xml_nodes,
        allow_dtd: limits.allow_dtd,
    };
    let (xml, _, _) = preflight::parse_text_with_depth(svg, &boundary).map_err(|e| Error::Parse(e.to_string()))?;
    if height(&xml, limits.tree_depth)?.is_none() {
        return Err(Error::TooDeep(limits.tree_depth));
    }
    expanded_bytes(&xml, limits)?;
    Ok(xml)
}
pub fn parse_text(svg: &str, limits: &Limits, options: &usvg::Options<'_>) -> Result<usvg::Tree, Error> {
    let xml = preflight(svg, limits)?;
    usvg::Tree::from_xmltree(&xml, options).map_err(|e| Error::Parse(e.to_string()))
}
/// Admission for cloned <use> subtrees, before usvg builds them. Cycles are refused, not expanded.
pub fn expanded_bytes(xml: &usvg::roxmltree::Document<'_>, limits: &Limits) -> Result<u64, Error> {
    let mut ids = HashMap::new();
    for n in xml.descendants().filter(|n| n.is_element()) {
        if let Some(id) = n.attribute("id") {
            ids.entry(id).or_insert(n.id());
        }
    }
    let mut totals: HashMap<usvg::roxmltree::NodeId, (usize, u64)> = HashMap::new();
    let mut visiting = std::collections::HashSet::new();
    let mut stack = vec![(xml.root_element().id(), false)];
    let mut visits = 0usize;
    while let Some((id, leave)) = stack.pop() {
        visits = visits.saturating_add(1);
        if visits > (limits.xml_nodes as usize).saturating_mul(8) {
            return Err(Error::TooManyNodes);
        }
        let Some(n) = xml.get_node(id) else { continue };
        let mut children: Vec<_> = n.children().filter(|n| n.is_element()).map(|n| n.id()).collect();
        if n.tag_name().name() == "use" {
            for a in n.attributes().filter(|a| a.name() == "href") {
                if let Some(target) = a.value().trim().strip_prefix('#').and_then(|id| ids.get(id)) {
                    children.push(*target);
                }
            }
        }
        if leave {
            // Conservative admission weight: node/style storage and parsed path/string expansion.
            let strings = n
                .attributes()
                .map(|a| a.value().len() as u64)
                .chain(n.children().filter(|n| n.is_text()).filter_map(|n| n.text()).map(|s| s.len() as u64))
                .fold(0u64, u64::saturating_add);
            let (mut nodes, mut bytes) = (1usize, 1024u64.saturating_add(strings.saturating_mul(16)));
            for c in children {
                let (cn, cb) = totals.get(&c).copied().unwrap_or((0, 0));
                nodes = nodes.saturating_add(cn);
                bytes = bytes.saturating_add(cb);
            }
            if nodes > limits.xml_nodes as usize {
                return Err(Error::TooManyNodes);
            }
            if bytes > limits.tree_bytes {
                return Err(Error::TooManyBytes);
            }
            totals.insert(id, (nodes, bytes));
            visiting.remove(&id);
        } else {
            if totals.contains_key(&id) {
                continue;
            }
            if !visiting.insert(id) {
                return Err(Error::TooManyNodes);
            }
            stack.push((id, true));
            stack.extend(children.into_iter().rev().map(|c| (c, false)));
        }
    }
    Ok(totals.get(&xml.root_element().id()).map_or(0, |v| v.1))
}
#[derive(Default)]
struct Used {
    bytes: AtomicU64,
    expanded: AtomicU64,
    pixels: AtomicU64,
    images: AtomicU64,
    metadata: AtomicU64,
}
fn charge(counter: &AtomicU64, amount: u64, limit: u64) -> bool {
    let mut current = counter.load(Ordering::Relaxed);
    loop {
        let Some(next) = current.checked_add(amount).filter(|n| *n <= limit) else {
            return false;
        };
        match counter.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(latest) => current = latest,
        }
    }
}

/// Admission/accounting shared by every data URL in one font SVG document.
#[derive(Clone)]
pub struct ImageResolver {
    limits: Limits,
    used: Arc<Used>,
}
impl ImageResolver {
    pub fn new(limits: Limits) -> Self {
        Self { limits, used: Arc::new(Used::default()) }
    }
    pub fn with_metadata(limits: Limits, bytes: u64) -> Option<Self> {
        let result = Self::new(limits);
        charge(&result.used.metadata, bytes, limits.tree_bytes).then_some(result)
    }
    pub fn metadata_bytes(&self) -> u64 {
        self.used.metadata.load(Ordering::Relaxed)
    }
    pub fn resolver(&self) -> usvg::ImageHrefResolver<'static> {
        resolver(self.limits, self.used.clone(), 0)
    }
    /// Reserve canonical PNG decode/conversion scratch in addition to renderer layer buffers.
    pub fn decoder_bytes(&self) -> u64 {
        self.used.pixels.load(Ordering::Relaxed).saturating_mul(16).saturating_add(self.used.images.load(Ordering::Relaxed).saturating_mul(64 << 10))
    }
}
pub fn image_resolver(limits: Limits) -> usvg::ImageHrefResolver<'static> {
    ImageResolver::new(limits).resolver()
}

fn resolver(limits: Limits, used: Arc<Used>, depth: usize) -> usvg::ImageHrefResolver<'static> {
    let data = Box::new(move |mime: &str, bytes: Arc<Vec<u8>>, options: &usvg::Options<'_>| {
        if !charge(&used.bytes, bytes.len() as u64, limits.embedded_bytes as u64) {
            return None;
        }
        let format = imagenor_codecs::detect(&bytes);
        if matches!(format, Some(imagenor_codecs::Format::Png | imagenor_codecs::Format::Jpeg | imagenor_codecs::Format::Gif | imagenor_codecs::Format::WebP)) {
            if !matches!(mime, "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp" | "text/plain") {
                return None;
            }
            let pixels = limits.embedded_raster_pixels.saturating_sub(used.pixels.load(Ordering::Relaxed));
            if pixels == 0 {
                return None;
            }
            let decode = imagenor_codecs::DecodeOptions {
                limits: imagenor_codecs::Limits { max_width: 16_384, max_height: 16_384, max_pixels: pixels, max_alloc: 128 << 20 },
                ..Default::default()
            };
            let image = imagenor_codecs::decode_with(&bytes, &decode).ok()?;
            let count = u64::from(image.width()).checked_mul(u64::from(image.height()))?;
            if !charge(&used.pixels, count, limits.embedded_raster_pixels) {
                return None;
            }
            let png = raster_png(&image)?;
            if !charge(&used.metadata, png.len() as u64, limits.tree_bytes) {
                return None;
            }
            used.images.fetch_add(1, Ordering::Relaxed);
            return Some(usvg::ImageKind::PNG(Arc::new(png)));
        }
        if depth >= limits.embedded_depth || !matches!(mime, "image/svg+xml" | "text/plain") {
            return None;
        }
        let text = svgz::text(&bytes, limits.embedded_bytes).ok()?;
        if !charge(&used.expanded, text.len() as u64, limits.embedded_bytes as u64) {
            return None;
        }
        let xml = preflight(&text, &limits).ok()?;
        if xml.root_element().tag_name().name() != "svg" {
            return None;
        }
        let metadata = expanded_bytes(&xml, &limits).ok()?;
        if !charge(&used.metadata, metadata, limits.tree_bytes) {
            return None;
        }
        let child = usvg::Options {
            default_size: options.default_size,
            fontdb: options.fontdb.clone(),
            image_href_resolver: resolver(limits, used.clone(), depth + 1),
            shape_rendering: options.shape_rendering,
            style_sheet: options.style_sheet.clone(),
            ..Default::default()
        };
        usvg::Tree::from_xmltree(&xml, &child).ok().map(usvg::ImageKind::SVG)
    });
    usvg::ImageHrefResolver { resolve_data: data, resolve_string: Box::new(|_, _| None) }
}
/// Resvg receives a canonical bounded RGBA PNG. Native decoders validate allocation sizes;
/// ICC conversion happens before 8-bit quantization, including Display P3 and CMYK images.
fn raster_png(image: &imagenor_codecs::Image) -> Option<Vec<u8>> {
    use imagenor_cms::{Builtin, ColorSpace, Intent, Profile, Transform};
    use imagenor_codecs::{ChannelLayout as L, SampleType};
    let layout = image.layout();
    let (space, builtin) = match layout {
        L::Rgb | L::Rgba => (ColorSpace::Rgb, Builtin::Srgb),
        L::Cmyk | L::CmykA => (ColorSpace::Cmyk, Builtin::CoatedCmyk),
        L::Gray | L::GrayA => (ColorSpace::Gray, Builtin::SGray),
        L::Lab | L::LabA => (ColorSpace::Lab, Builtin::LabD50),
    };
    let parsed = image.icc.as_deref().and_then(|b| Profile::parse(b).ok()).filter(|p| p.color_space == space);
    let cicp = image.cicp.filter(|_| space == ColorSpace::Rgb).and_then(|c| {
        let primaries = if c.primaries == 2 && c.is_hdr() { 9 } else { c.primaries };
        imagenor_cms::builtin::cicp_rgb(primaries, c.transfer, image.sample_type().is_float())
    });
    let source = parsed.as_ref().or(cicp.as_ref()).unwrap_or(builtin.profile());
    let transform = Transform::new(source, Builtin::Srgb.profile(), Intent::RelativeColorimetric, true).ok()?;
    let n = layout.channels();
    let colors = layout.color_channels();
    let mut rgba = imagenor_codecs::Image::new(image.width(), image.height(), L::Rgba, SampleType::U8).ok()?;
    for (i, out) in rgba.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let mut input = [0f32; 4];
        for (c, v) in input.iter_mut().enumerate().take(colors) {
            *v = image.sample_normalized(i * n + c);
        }
        let mut rgb = [0f32; 3];
        transform.eval_fast(&input[..colors], &mut rgb);
        for (c, v) in rgb.iter().enumerate() {
            out[c] = (v.clamp(0., 1.) * 255.).round() as u8;
        }
        let alpha = if layout.has_alpha() { image.sample_normalized(i * n + colors) } else { 1. };
        out[3] = (alpha.clamp(0., 1.) * 255.).round() as u8;
    }
    imagenor_codecs::encode(&rgba, imagenor_codecs::Format::Png, &Default::default()).ok()
}
const INHERITED: [&str; 6] = ["fill", "stroke", "marker", "marker-start", "marker-mid", "marker-end"];

/// Properties that name other elements and that the cascade does not track by itself.
const MARKERS: [&str; 4] = ["marker", "marker-start", "marker-mid", "marker-end"];

/// The ids of the `url(#id)` references in a property value.
fn urls(value: &str) -> impl Iterator<Item = &str> {
    value.split("url(").skip(1).filter_map(|rest| {
        let id = rest.trim_start().trim_start_matches(['"', '\'']).strip_prefix('#')?;
        id.split([')', '"', '\'']).next().map(str::trim).filter(|id| !id.is_empty())
    })
}

type XNode<'a, 'i> = usvg::roxmltree::Node<'a, 'i>;

/// How deep the elements of `xml` nest as usvg walks them (the root alone is 1); `None` past
/// `most`. Without recursion.
///
/// What counts is the tree usvg converts, not the XML alone: a `<use>` holds a copy of what it
/// refers to, and a clip path, mask, pattern, marker or filter is converted where it is used
/// (`clip-path: url(#a)` on an element of a clip path makes a chain as deep as there are clip
/// paths). So each element's depth is the deepest of what it holds and what it refers to, by
/// attribute, `style` and style sheet. A loop of references is not deep: usvg leaves it out.
///
/// An error when a style sheet names elements and cannot be read here as usvg reads it (a
/// selector or at-rule this crate's cascade does not apply, a sheet for another medium, a sheet
/// past its size or work limits): the nesting such a sheet makes cannot be measured.
pub fn height(xml: &usvg::roxmltree::Document<'_>, most: usize) -> Result<Option<usize>, Error> {
    let elements = || xml.descendants().filter(|n| n.is_element());
    // The first element of an id, as usvg resolves references: a later one of the same id would
    // hide a deep target behind a shallow one.
    let mut ids: HashMap<&str, XNode> = HashMap::new();
    for n in elements() {
        if let Some(id) = n.attribute("id") {
            ids.entry(id).or_insert(n);
        }
    }
    let mut warnings = Vec::new();
    let rules =
        css::parse_stylesheets(xml.root_element(), &MARKERS, "", &mut warnings).map_err(|e| Error::Stylesheet(e.0.trim_start_matches(": ").to_string()));
    let sheets = || elements().filter(|n| n.tag_name().name() == "style");
    let names_elements = sheets().any(|n| n.text().is_some_and(|t| t.contains("url(")));
    let rules = match rules {
        Ok(rules) => rules,
        // A sheet that names no element adds no nesting, whatever else is in it.
        Err(_) if !names_elements => Vec::new(),
        Err(e) => return Err(e),
    };
    if names_elements {
        if let Some(w) = warnings.first() {
            return Err(Error::Stylesheet(w.clone()));
        }
        if sheets().any(|n| n.attribute("media").is_some_and(|m| !matches!(m.trim(), "" | "all" | "screen"))) {
            return Err(Error::Stylesheet("a style sheet for another medium names elements".into()));
        }
    }
    let nothing = css::StyleMap::new();
    let mut checks = 0usize;
    // The elements `n` refers to, each with whether `n`'s descendants use it too.
    let mut references = |n: XNode, out: &mut Vec<(usvg::roxmltree::NodeId, bool)>| -> Result<(), Error> {
        for a in n.attributes().filter(|a| a.name() == "href") {
            out.extend(a.value().trim().strip_prefix('#').and_then(|id| ids.get(id)).map(|t| (t.id(), false)));
        }
        for (name, value) in css::computed_style(n, &nothing, &rules, &MARKERS, &mut checks) {
            let inherited = INHERITED.contains(&name.as_str());
            out.extend(urls(&value).filter_map(|id| ids.get(id)).map(|t| (t.id(), inherited)));
        }
        if checks > css::MAX_CSS_SELECTOR_CHECKS {
            return Err(Error::Stylesheet("the style sheet is too large for this many elements".into()));
        }
        Ok(())
    };
    // How deep each element's own tree goes, itself included; 0 while it is being worked out: a
    // reference back to it then is a loop, which usvg leaves out.
    let mut heights: HashMap<usvg::roxmltree::NodeId, usize> = HashMap::new();
    enum Step {
        Enter(usvg::roxmltree::NodeId),
        Leave(usvg::roxmltree::NodeId, Vec<(usvg::roxmltree::NodeId, bool)>),
    }
    let mut stack = vec![Step::Enter(xml.root_element().id())];
    while let Some(step) = stack.pop() {
        match step {
            Step::Enter(id) => {
                let Some(n) = xml.get_node(id) else { continue };
                match heights.entry(id) {
                    Entry::Occupied(_) => continue,
                    Entry::Vacant(v) => v.insert(0),
                };
                let mut refs = vec![];
                references(n, &mut refs)?;
                let targets: Vec<usvg::roxmltree::NodeId> = refs.iter().map(|(t, _)| *t).collect();
                stack.push(Step::Leave(id, refs));
                stack.extend(n.children().filter(|c| c.is_element()).map(|c| c.id()).chain(targets).map(Step::Enter));
            }
            Step::Leave(id, refs) => {
                let Some(n) = xml.get_node(id) else { continue };
                let of = |id: usvg::roxmltree::NodeId| heights.get(&id).copied().unwrap_or(0);
                let held = n.children().filter(|c| c.is_element()).map(|c| of(c.id())).max().unwrap_or(0);
                let used = |inherited: bool| refs.iter().filter(|(_, i)| *i == inherited).map(|(t, _)| of(*t)).max().unwrap_or(0);
                let height = 1 + held.max(used(false)) + used(true);
                if height > most {
                    return Ok(None);
                }
                heights.insert(id, height);
            }
        }
    }
    Ok(Some(heights.get(&xml.root_element().id()).copied().unwrap_or(0)))
}

#[cfg(test)]
mod native_tests {
    use super::*;
    #[test]
    fn embedded_p3_icc_and_cicp_convert_before_png_quantization() {
        use imagenor_codecs::{ChannelLayout, Cicp, Image, SampleType};
        let mut image = Image::new(1, 1, ChannelLayout::Rgba, SampleType::U8).unwrap();
        image.data_mut().copy_from_slice(&[204, 102, 51, 128]);
        image.icc = Some(imagenor_cms::Builtin::DisplayP3.profile().to_bytes().as_ref().clone());
        let icc = raster_png(&image).unwrap();
        image.icc = None;
        image.cicp = Some(Cicp { primaries: 12, transfer: 13, matrix: 0, full_range: true });
        let cicp = raster_png(&image).unwrap();
        assert_eq!(icc, cicp);
        let decoded = imagenor_codecs::decode(&icc).unwrap();
        assert_eq!(decoded.data()[3], 128);
        assert_ne!(&decoded.data()[..3], &[204, 102, 51]);
    }
    #[test]
    fn external_glyph_images_never_resolve_files() {
        let r = image_resolver(Limits::default());
        assert!((r.resolve_string)("/etc/passwd", &usvg::Options::default()).is_none());
        assert!((r.resolve_string)("file:///tmp/glyph.png", &usvg::Options::default()).is_none());
    }
    #[test]
    fn nested_svg_metadata_shares_the_outer_budget() {
        let limits = Limits { tree_bytes: 10_000, ..Limits::default() };
        let child = Arc::new(br#"<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"><rect width="1" height="1"/></svg>"#.to_vec());
        let full = ImageResolver::with_metadata(limits, 9_000).unwrap();
        assert!((full.resolver().resolve_data)("image/svg+xml", child.clone(), &usvg::Options::default()).is_none());
        let empty = ImageResolver::new(limits);
        assert!((empty.resolver().resolve_data)("image/svg+xml", child, &usvg::Options::default()).is_some());
        assert!(empty.metadata_bytes() > 1_000);
        assert!(ImageResolver::with_metadata(limits, 10_001).is_none());
    }
    #[test]
    fn expanded_use_metadata_is_bounded_and_cycles_fail() {
        let limits = Limits { tree_bytes: 1024, ..Limits::default() };
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><g id="a"><rect width="1" height="1"/></g></defs><use href="#a"/><use href="#a"/></svg>"##;
        assert!(preflight(svg, &limits).is_err());
        let cycle = r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="a"><use href="#a"/></g></svg>"##;
        assert!(preflight(cycle, &Limits::default()).is_err());
    }
}
