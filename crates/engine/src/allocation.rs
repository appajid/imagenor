//! Fallible buffers used by memory-intensive document operations.

use crate::{EngineError, Result};

#[cfg(test)]
thread_local! {
    static FAIL_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Reserve and initialize a buffer without invoking the allocator's abort-on-OOM path.
pub(crate) fn filled<T: Clone>(len: usize, value: T, purpose: &str) -> Result<Vec<T>> {
    let mut out = capacity(len, purpose)?;
    out.resize(len, value);
    Ok(out)
}

/// Reserve a vector for a known number of operation results.
pub(crate) fn capacity<T>(len: usize, purpose: &str) -> Result<Vec<T>> {
    let bytes = len.checked_mul(std::mem::size_of::<T>()).ok_or_else(|| error(purpose, "requested size overflowed"))?;
    #[cfg(test)]
    if failpoint_hits() {
        return Err(error(purpose, "not enough memory"));
    }
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| error(purpose, &format!("not enough memory for {bytes} bytes")))?;
    Ok(out)
}

/// Check an operation boundary where downstream encoders/decoders allocate internally.
/// The test-only failpoint lets command tests prove their transaction boundary.
pub(crate) fn checkpoint(purpose: &str) -> Result<()> {
    #[cfg(test)]
    if failpoint_hits() {
        return Err(error(purpose, "not enough memory"));
    }
    let _ = purpose;
    Ok(())
}

/// Copy a region into an explicitly reserved buffer.
pub(crate) fn read_region(surface: &imagenor_raster::Surface, area: imagenor_geom::Rect, purpose: &str) -> Result<Vec<f32>> {
    let len = (area.width() as usize)
        .checked_mul(area.height() as usize)
        .and_then(|n| n.checked_mul(surface.channels()))
        .ok_or_else(|| error(purpose, "requested size overflowed"))?;
    let mut out = filled(len, 0.0, purpose)?;
    surface.read_region_into(area, &mut out);
    Ok(out)
}

/// Most bytes of dense working buffers one command may hold while it expands sparse content (or
/// the canvas) into flat arrays: the allowance Image Size resamples within. A document stores
/// only the tiles it holds, so a huge empty canvas makes a small file whose flat copy would need
/// far more than any machine has.
pub(crate) const MAX_DENSE_BYTES: u64 = crate::image_cmds::MAX_RESAMPLE_BYTES;

/// Most bytes of one new layer a command may fill over its whole area (a flatten, stamp or merge
/// result, rendered in bands into tiles): one more layer the size of the document's largest,
/// which the machine holding that document can hold too. Far above [`MAX_DENSE_BYTES`] on 64-bit
/// targets, so a large 16- or 32-bit document still flattens; the largest canvas's (300000 px a
/// side, hundreds of gigabytes) is refused.
pub(crate) const MAX_LAYER_BYTES: u64 = if cfg!(target_pointer_width = "64") { 32 << 30 } else { 2 << 30 };

/// Refuses, before anything is allocated, an operation that would hold `bytes_per_px` bytes of
/// dense buffers for every pixel of `area` at once.
pub(crate) fn check_dense(area: imagenor_geom::Rect, bytes_per_px: u64, purpose: &str) -> Result<()> {
    check_dense_with(area, bytes_per_px, 0, purpose)
}

/// [`check_dense`] with `extra` bytes held beside the area's (such as converted layers).
pub(crate) fn check_dense_with(area: imagenor_geom::Rect, bytes_per_px: u64, extra: u64, purpose: &str) -> Result<()> {
    check_budget(area, bytes_per_px, extra, MAX_DENSE_BYTES, purpose)
}

/// [`check_dense`] against a `limit` in bytes, for an operation whose one buffer must stay below
/// what the allocator can be expected to give, not only below the budget of the whole command.
pub(crate) fn check_dense_within(area: imagenor_geom::Rect, bytes_per_px: u64, limit: u64, purpose: &str) -> Result<()> {
    check_budget(area, bytes_per_px, 0, limit, purpose)
}

/// Refuses, before anything is rendered, a new layer of `bytes_per_px` bytes a pixel filling
/// `area` past [`MAX_LAYER_BYTES`].
pub(crate) fn check_layer(area: imagenor_geom::Rect, bytes_per_px: u64, purpose: &str) -> Result<()> {
    check_budget(area, bytes_per_px, 0, MAX_LAYER_BYTES, purpose)
}

/// Refuses, before anything is rendered, a layer whose whole tiles over `area` would take past
/// [`MAX_LAYER_BYTES`]: a render writes every tile the area crosses before it prunes, and a thin
/// area (one row across a wide reach) crosses far more tile storage than its own pixels.
pub(crate) fn check_layer_tiles(area: imagenor_geom::Rect, format: &imagenor_color::PixelFormat, purpose: &str) -> Result<()> {
    let bytes = imagenor_raster::tile_storage_bytes(area, format);
    if bytes <= MAX_LAYER_BYTES {
        return Ok(());
    }
    Err(EngineError::Other(format!(
        "{purpose} would need {} MB of tiles for a {} x {} px area (limit {} MB); the document was not changed",
        bytes >> 20,
        area.width(),
        area.height(),
        MAX_LAYER_BYTES >> 20
    )))
}

fn check_budget(area: imagenor_geom::Rect, bytes_per_px: u64, extra: u64, limit: u64, purpose: &str) -> Result<()> {
    let px = u64::from(area.width()).saturating_mul(u64::from(area.height()));
    let bytes = px.saturating_mul(bytes_per_px).saturating_add(extra);
    if bytes <= limit {
        return Ok(());
    }
    Err(EngineError::Other(format!(
        "{purpose} would need {} MB of working memory for a {} x {} px area (limit {} MB); the document was not changed",
        bytes >> 20,
        area.width(),
        area.height(),
        limit >> 20
    )))
}

pub(crate) fn error(purpose: &str, detail: &str) -> EngineError {
    EngineError::Other(format!("not enough memory for {purpose} ({detail}); the document was not changed"))
}

#[cfg(test)]
pub(crate) fn fail_next_for_test() {
    FAIL_NEXT.with(|flag| flag.set(true));
}

/// Fail the fallible allocation or checkpoint after `skip` clean attempts, then stop.
/// `fail_after_for_test(0)` is equivalent to [`fail_next_for_test`].
#[cfg(test)]
pub(crate) fn fail_after_for_test(skip: usize) {
    FAIL_AFTER.with(|flag| flag.set(Some(skip)));
}

/// Whether a test failpoint trips here: the single-shot flag, or the counted flag
/// once its `skip` attempts have passed cleanly earlier. The shot does not advance the
/// counted flag: a one-shot failure is not itself a clean attempt.
#[cfg(test)]
fn failpoint_hits() -> bool {
    if FAIL_NEXT.with(|flag| flag.replace(false)) {
        return true;
    }
    FAIL_AFTER.with(|flag| match flag.get() {
        Some(0) => {
            flag.set(None);
            true
        }
        Some(rest) => {
            flag.set(Some(rest - 1));
            false
        }
        None => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocation_failure_is_reported_without_panicking() {
        fail_next_for_test();
        let result = filled::<u8>(16, 0, "test image");
        assert!(result.as_ref().is_err_and(|e| e.to_string().contains("not enough memory for test image")));
    }

    #[test]
    fn fail_after_trips_only_on_the_counted_attempt() {
        fail_after_for_test(2);
        assert!(filled::<u8>(4, 0, "one").is_ok(), "the counted failpoint lets the first attempts pass cleanly");
        assert!(filled::<u8>(4, 0, "two").is_ok());
        assert!(filled::<u8>(4, 0, "three").is_err_and(|e| e.to_string().contains("not enough memory for three")));
        // The flag is consumed by the trip: later attempts are clean again.
        assert!(filled::<u8>(4, 0, "four").is_ok());
    }

    #[test]
    fn the_one_shot_does_not_spend_the_counted_failpoint() {
        // One-shot and counted flags both armed: the shot trips the first attempt, and that
        // failure is not a clean attempt, so the counter still has one to go past (review note
        // on #7353). Afterwards the counted attempt trips as usual.
        fail_after_for_test(1);
        fail_next_for_test();
        assert!(filled::<u8>(4, 0, "shot").is_err_and(|e| e.to_string().contains("not enough memory for shot")));
        assert!(filled::<u8>(4, 0, "skipped").is_ok(), "the counted attempt has not run out of clean attempts");
        assert!(filled::<u8>(4, 0, "counted").is_err_and(|e| e.to_string().contains("not enough memory for counted")));
        assert!(filled::<u8>(4, 0, "done").is_ok());
    }

    #[test]
    fn budgets_refuse_oversized_areas_without_overflowing() {
        use imagenor_geom::Rect;
        assert!(check_dense(Rect::from_xywh(0, 0, 20_000, 20_000), 16, "test").is_ok());
        assert!(check_dense(Rect::from_xywh(0, 0, 300_000, 300_000), 16, "test").is_err_and(|e| e.to_string().contains("working memory")));
        // Overflowing sizes saturate instead of wrapping into a small number.
        assert!(check_dense(Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX), u64::MAX, "test").is_err());
        // The largest canvas's composite doesn't fit, even as a layer.
        assert!(check_layer(Rect::from_xywh(0, 0, 300_000, 300_000), 4, "test").is_err());
    }
}
