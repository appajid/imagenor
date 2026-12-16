//! Generate original 4x2 fixtures for an independent PDF separating rasteriser.
use imagenor_color::{Color, ColorMode, PixelFormat, SampleType};
use imagenor_doc::{AlphaChannel, Document, Layer};
use imagenor_geom::Size;
use imagenor_io::{ExportOptions, export};
use imagenor_raster::Surface;
use std::{path::PathBuf, sync::Arc};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(std::env::args().nth(1).ok_or("provide an output directory")?);
    std::fs::create_dir_all(&dir)?;
    for (name, mode) in [("rgb", ColorMode::Rgb), ("cmyk", ColorMode::Cmyk), ("multichannel", ColorMode::Multichannel)] {
        let mut d = Document::new(name, Size::new(4, 2), mode, SampleType::U8);
        d.resolution_dpi = 72.0;
        if mode != ColorMode::Multichannel {
            let mut s = Surface::new(d.pixel_format());
            s.fill_rect(d.bounds(), if mode == ColorMode::Cmyk { &[0.2, 0.4, 0.6, 0.1, 1.0] } else { &[1.0, 1.0, 1.0, 1.0] });
            d.layers.push(Layer::new("Paper", imagenor_doc::LayerContent::Raster(s)));
        }
        if mode == ColorMode::Cmyk {
            d.icc_profile = Some(Arc::new(imagenor_cms::bundled::find("gracol-2013-crpc6").ok_or("profile missing")?.bytes.to_vec()));
        }
        for (ink_name, values, ink) in [("InkA", [1.0, 0.25, 0.75, 0.0], Color::rgb(0.2, 0.6, 0.8)), ("InkB", [0.0, 0.5, 1.0, 0.0], Color::rgb(0.9, 0.3, 0.1))]
        {
            let mut s = Surface::new(PixelFormat::GRAY8);
            s.write_region(d.bounds(), &values.repeat(2));
            let mut ch = AlphaChannel::new(ink_name, s);
            ch.spot = Some((ink, 0.5));
            d.channels.push(ch);
        }
        if mode == ColorMode::Multichannel {
            let mut s = Surface::new(PixelFormat::GRAY8);
            s.write_region(d.bounds(), &[1.0, 0.25, 0.75, 0.0].repeat(2));
            d.channels.push(AlphaChannel::new("MaskInk", s));
        }
        std::fs::write(dir.join(format!("{name}.pdf")), export(&d, "fixture.pdf", &Default::default())?.bytes)?;
        if mode != ColorMode::Multichannel {
            std::fs::write(
                dir.join(format!("{name}-base.pdf")),
                export(&d, "fixture.pdf", &ExportOptions { pdf_spot_plates: false, ..Default::default() })?.bytes,
            )?;
        }
    }
    println!("Wrote original RGB, CMYK and Multichannel separation fixtures to {}", dir.display());
    Ok(())
}
