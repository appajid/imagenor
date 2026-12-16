//! A synthetic 24 MP before/after comparison of placed-source edge sampling.
use imagenor_algo::transform::{Homography, Interp, warp_surface, warp_surface_in_canvas};
use imagenor_color::PixelFormat;
use imagenor_geom::Rect;
use imagenor_raster::Surface;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let canvas = Rect::new(0, 0, 6000, 4000);
    let mut source = Surface::new(PixelFormat::RGBA8);
    source.fill_rect(canvas, &[0.2, 0.4, 0.7, 1.0]);
    let map = Homography([0.5, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 1.0]);
    let start = Instant::now();
    let previous = warp_surface(&source, canvas, &map, Interp::Bicubic)?;
    let before_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let corrected = warp_surface_in_canvas(&source, canvas, &map, Interp::Bicubic, canvas)?;
    let after_ms = start.elapsed().as_secs_f64() * 1000.0;
    let before_alpha = previous.rgba(0, 0)[3];
    let after_alpha = corrected.rgba(0, 0)[3];
    if after_alpha < 1.0 || before_alpha >= after_alpha {
        return Err("edge regression: the corrected opaque corner must remain fully opaque".into());
    }
    println!(
        "{{\"sourcePixels\":24000000,\"scale\":0.5,\"previousMs\":{before_ms:.3},\"canvasAwareMs\":{after_ms:.3},\"previousCornerAlpha\":{before_alpha},\"canvasAwareCornerAlpha\":{after_alpha}}}"
    );
    Ok(())
}
