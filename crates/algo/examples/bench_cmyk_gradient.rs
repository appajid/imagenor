//! Reproducible 24 MP Gradient ink-blend benchmark; compare the same command before/after.
use imagenor_algo::paint::{GradientShape, paint_gradient};
use imagenor_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use imagenor_geom::Rect;
use imagenor_raster::Surface;
use std::{hint::black_box, time::Instant};

fn main() {
    let area = Rect::new(0, 0, 6000, 4000);
    let mut surface = Surface::new(PixelFormat { mode: ColorMode::Cmyk, sample: SampleType::U8, alpha: true });
    surface.fill_rect(area, &[0.1, 0.55, 0.3, 0.2, 1.0]);
    let stops = [(0.0, [0.12, 0.47, 0.86, 1.0]), (1.0, [0.94, 0.78, 0.16, 1.0])];
    let start = Instant::now();
    paint_gradient(&mut surface, area, (0.0, 0.0), (6000.0, 0.0), GradientShape::Linear, &stops, false, 0.8, BlendMode::Multiply, false, None, false);
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    println!("gradient_cmyk_24mp_ms={elapsed:.2},pixel={:?}", black_box(surface.pixel(3000, 2000)));
    black_box(surface);
}
