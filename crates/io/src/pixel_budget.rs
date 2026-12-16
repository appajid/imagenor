//! Pixel-working-set admission before PSD/TIFF raster materialisation.
//! Encoded metadata and smart-filter caches are separately bounded by their existing readers.
use imagenor_psd::LayerRecord;

/// Conservative tile, decoded-plane and native f32 scratch allowance. Counts all records,
/// including hidden ones; deduplication after import can only reduce retained pixel storage.
pub(crate) fn estimate(w: u32, h: u32, channels: u16, depth: u16, layers: &[LayerRecord]) -> u64 {
    let plane = |w: u64, h: u64, n: u64| {
        let bps = u64::from(depth).div_ceil(8).max(1);
        let tile = w
            .saturating_add(255)
            .div_ceil(256)
            .saturating_mul(h.saturating_add(255).div_ceil(256))
            .saturating_mul(256 * 256)
            .saturating_mul(n)
            .saturating_mul(bps);
        let decoded = w.saturating_mul(h).saturating_mul(n).saturating_mul(bps + 4);
        tile.saturating_mul(2).saturating_add(decoded)
    };
    let mut total = plane(u64::from(w), u64::from(h), u64::from(channels).max(4));
    for layer in layers {
        let (w, h) = (layer.rect.width().max(0) as u64, layer.rect.height().max(0) as u64);
        total = total.saturating_add(plane(w, h, (layer.channels.len() as u64).max(4)));
        for channel in &layer.channels {
            if channel.id < -1 {
                let rect = layer.channel_rect(channel.id);
                total = total.saturating_add(plane(rect.width().max(0) as u64, rect.height().max(0) as u64, 1));
            }
        }
    }
    total
}
pub(crate) fn check(required: u64, limit: u64) -> Result<(), crate::IoError> {
    if limit > 0 && required > limit { Err(crate::IoError::PixelBudget { required, limit }) } else { Ok(()) }
}

/// Existing document pixel tiles, including aliases and auxiliary surfaces, counted once.
pub(crate) fn document_bytes(doc: &imagenor_doc::Document) -> u64 {
    use imagenor_doc::LayerContent;
    let mut seen = std::collections::HashSet::new();
    let mut total = 0u64;
    let mut visit = |surface: &imagenor_raster::Surface| {
        for (_, tile) in surface.tiles() {
            if seen.insert(std::sync::Arc::as_ptr(tile) as usize) {
                total = total.saturating_add(tile.bytes().len() as u64);
            }
        }
    };
    for (_, _, layer) in doc.walk() {
        if let Some(s) = layer.surface() {
            visit(s);
        }
        if let Some(m) = &layer.mask {
            visit(&m.surface);
        }
        if let Some(c) = &layer.fill_cache {
            visit(&c.surface);
        }
        if let LayerContent::Smart(s) = &layer.content
            && let Some(m) = &s.filter_mask
        {
            visit(&m.surface);
        }
        if let Some(v) = &layer.video {
            for f in v.frames.iter().chain(v.original_frames.iter().flatten()) {
                visit(f);
            }
        }
    }
    for c in doc.channels.iter().chain(&doc.quick_mask) {
        visit(&c.surface);
    }
    for p in &doc.patterns {
        visit(&p.surface);
    }
    if let Some(s) = &doc.selection {
        visit(s);
    }
    total
}
