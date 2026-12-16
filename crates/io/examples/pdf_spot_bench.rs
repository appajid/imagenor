//! Release export cost for 24 MP native CMYK PDF, with and without three spot plates.
use imagenor_color::{Color, ColorMode, PixelFormat, SampleType};
use imagenor_doc::{AlphaChannel, Document};
use imagenor_geom::Size;
use imagenor_io::{ExportOptions, export};
use imagenor_raster::Surface;
use std::{sync::Arc, time::Instant};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut d = Document::with_background("PDF inks", Size::new(6000, 4000), ColorMode::Cmyk, SampleType::U8, Color::WHITE);
    d.icc_profile = Some(Arc::new(imagenor_cms::bundled::find("gracol-2013-crpc6").ok_or("profile missing")?.bytes.to_vec()));
    for i in 0..3 {
        let mut s = Surface::new(PixelFormat::GRAY8);
        s.fill_rect(d.bounds(), &[0.25 * (i + 1) as f32]);
        let mut ch = AlphaChannel::new(format!("Ink{i}"), s);
        ch.spot = Some((Color::rgb(0.2, 0.6, 0.8), 0.5));
        d.channels.push(ch);
    }
    for enabled in [false, true] {
        for rep in 0..3 {
            let start = Instant::now();
            let out = export(&d, "x.pdf", &ExportOptions { pdf_spot_plates: enabled, ..Default::default() })?;
            let count = out.bytes.windows(11).filter(|w| *w == b"/Separation").count();
            if count != if enabled { 3 } else { 0 } {
                return Err("unexpected plate count".into());
            }
            println!("pixels=24000000 spots={count} rep={rep} bytes={} elapsed_ms={:.2}", out.bytes.len(), start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    Ok(())
}
