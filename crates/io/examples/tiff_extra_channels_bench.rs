//! Release timing and exact readback for 24 MP CMYK TIFFs, with and without three extra planes.
use imagenor_codecs::{self as codecs, ChannelLayout, EncodeOptions, ExtraSample, Format, Image, TiffCompression};
use std::time::Instant;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = (6000u32, 4000u32);
    let n = w as usize * h as usize;
    let pixels: Vec<u8> = (0..n).flat_map(|i| [i as u8, (i / 17) as u8, (i / 251) as u8, 90]).collect();
    let mut image = Image::from_u8(w, h, ChannelLayout::Cmyk, pixels)?;
    image.icc = Some(imagenor_cms::bundled::find("gracol-2013-crpc6").ok_or("bundled profile missing")?.bytes.to_vec());
    for extra in [0, 3] {
        image.meta.extra_samples = (0..extra).map(|k| ExtraSample { kind: 0, data: (0..n).map(|i| ((i + k * 31) % 256) as u8).collect() }).collect();
        for rep in 0..3 {
            let start = Instant::now();
            let bytes = codecs::encode(&image, Format::Tiff, &EncodeOptions { tiff_compression: TiffCompression::Deflate, ..Default::default() })?;
            let encode_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            let read = codecs::decode(&bytes)?;
            let decode_ms = start.elapsed().as_secs_f64() * 1000.0;
            if read.data() != image.data() || read.icc != image.icc || read.meta.extra_samples != image.meta.extra_samples {
                return Err("TIFF changed native samples, profile or extra planes".into());
            }
            println!("pixels={n} extras={extra} rep={rep} encoded_bytes={} encode_ms={encode_ms:.2} decode_ms={decode_ms:.2} identical=true", bytes.len());
        }
    }
    Ok(())
}
