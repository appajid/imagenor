//! Synthetic 24 MP native CMYK shape and bounded sampling benchmark.
use imagenor_color::{Color, ColorMode, PixelFormat, SampleType};
use imagenor_doc::{Document, Fill, Layer, ShapeLayer, Size};
use imagenor_engine::sample_cmds::{SampleLayers, sample_cmyk_at, sample_rect_at};
use imagenor_geom::Rect;
use std::time::Instant;

fn main() {
    let canvas = Rect::new(0, 0, 6000, 4000);
    let format = PixelFormat::new(ColorMode::Cmyk, SampleType::U8, true);
    let shape = ShapeLayer {
        path: imagenor_vector::shapes::rect(0., 0., 6000., 4000.),
        fill: Some(Fill::Solid(Color { mode: ColorMode::Cmyk, c: [1., 0., 0., 0.], alpha: 1. })),
        ..Default::default()
    };
    let started = Instant::now();
    let surface = imagenor_vector::render_shape(&shape, format, canvas);
    let render_ms = started.elapsed().as_secs_f64() * 1000.;
    assert_eq!(surface.pixel(3000, 2000), vec![1., 0., 0., 0., 1.]);
    let mut doc = Document::new("Synthetic native CMYK", Size::new(6000, 4000), ColorMode::Cmyk, SampleType::U8);
    let mut layer = Layer::raster("Artwork", format);
    *layer.surface_mut().expect("raster layer") = surface;
    doc.layers.push(layer);
    let rect = sample_rect_at(3000., 2000., 101, Some(0.01), canvas).expect("sample box");
    let started = Instant::now();
    let sample = sample_cmyk_at(&doc, None, 3000., 2000., 101, Some(0.01), SampleLayers::All).expect("native sample");
    let sample_ms = started.elapsed().as_secs_f64() * 1000.;
    assert_eq!(sample, [1., 0., 0., 0.]);
    println!(
        "pixels=24000000 native_shape_ms={render_ms:.3} native_sample_ms={sample_ms:.3} sample_box={}x{} maximum_output_band_bytes={} native_inks={sample:?}",
        rect.width(),
        rect.height(),
        u64::from(rect.width()) * 32 * 5 * 4
    );
}
