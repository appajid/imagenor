//! Native ink density round trips and serialized spot/alpha convention in PSD and PSB.
use imagenor_color::{Color, ColorMode, PixelFormat, SampleType};
use imagenor_doc::{AlphaChannel, Document, Size};
use imagenor_io::{ExportOptions, export, import};
use imagenor_psd::PsdFile;
use imagenor_raster::Surface;
use std::sync::Arc;

#[test]
fn spots_use_complemented_planes_while_alpha_quick_mask_and_icc_remain() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Cmyk, ColorMode::Lab] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            for transparent in [false, true] {
                for ext in ["psd", "psb"] {
                    let mut d = Document::with_background("Plates", Size::new(4, 1), mode, depth, if transparent { Color::TRANSPARENT } else { Color::WHITE });
                    let fmt = PixelFormat::new(ColorMode::Grayscale, depth, false);
                    let canvas = d.bounds();
                    let channel = |name| {
                        let mut s = Surface::new(fmt);
                        s.write_region(canvas, &[1.0, 0.25, 0.75, 0.0]);
                        AlphaChannel::new(name, s)
                    };
                    let mut spot = channel("Authorised ink");
                    spot.spot = Some((Color { mode: ColorMode::Lab, c: [0.6, 0.2, 0.9, 0.0], alpha: 1.0 }, 0.5));
                    d.channels.push(spot);
                    d.channels.push(channel("Selection"));
                    d.quick_mask = Some(channel("Quick Mask"));
                    if mode == ColorMode::Cmyk {
                        d.icc_profile = Some(Arc::new(imagenor_cms::bundled::find("gracol-2013-crpc6").unwrap().bytes.to_vec()));
                    }
                    // A retained identifier list must be replaced, not duplicated.
                    d.metadata.psd_resources.push((1053, String::new(), Arc::new(vec![0; 20])));
                    let before = d.clone();
                    let name = format!("a.{ext}");
                    let bytes = export(&d, &name, &ExportOptions::default()).unwrap().bytes;
                    let f = PsdFile::from_bytes(&bytes).unwrap();
                    let count = usize::from(f.header.channels);
                    let raw = f.decode_merged().unwrap();
                    let size = 4 * depth.bytes();
                    let first = count - 3;
                    let expected = match depth {
                        SampleType::U8 => vec![0, 191, 64, 255],
                        SampleType::U16 => [0u16, 49151, 16384, 65535].into_iter().flat_map(u16::to_be_bytes).collect(),
                        SampleType::F32 => [0.0f32, 0.75, 0.25, 1.0].into_iter().flat_map(f32::to_be_bytes).collect(),
                    };
                    assert_eq!(&raw[first * size..(first + 1) * size], expected, "{mode:?} {depth:?} {ext} transparent={transparent}");
                    let alpha = match depth {
                        SampleType::U8 => vec![255, 64, 191, 0],
                        SampleType::U16 => [65535u16, 16384, 49151, 0].into_iter().flat_map(u16::to_be_bytes).collect(),
                        SampleType::F32 => [1.0f32, 0.25, 0.75, 0.0].into_iter().flat_map(f32::to_be_bytes).collect(),
                    };
                    assert_eq!(&raw[(first + 1) * size..(first + 2) * size], alpha);
                    assert_eq!(&raw[(first + 2) * size..(first + 3) * size], alpha);
                    assert_eq!(f.resources.iter().filter(|r| r.id == 1053).count(), 1);
                    let ids = f.resource(1053).unwrap().data.as_chunks::<4>().0.iter().map(|b| u32::from_be_bytes(*b)).collect::<Vec<_>>();
                    assert_eq!(ids, if transparent { vec![0, 3, 4, 5] } else { vec![3, 4, 5] });
                    let back = import(&name, &bytes).unwrap().document;
                    assert_eq!(back.channels.len(), 2);
                    assert!(back.channels[0].spot.is_some());
                    assert!(back.channels[1].spot.is_none());
                    assert!(back.quick_mask.is_some());
                    assert_eq!(back.icc_profile, d.icc_profile);
                    for (actual, want) in back.channels.iter().chain(back.quick_mask.iter()).zip(d.channels.iter().chain(d.quick_mask.iter())) {
                        assert!(
                            actual.surface.read_region(d.bounds()).iter().zip(want.surface.read_region(d.bounds())).all(|(a, b)| (a - b).abs() <= 1.0 / 255.0)
                        );
                    }
                    assert!(!back.metadata.psd_resources.iter().any(|(id, _, _)| *id == 1053));
                    assert_eq!(d, before, "export leaves source values and metadata intact");
                }
            }
        }
    }
}

#[test]
fn layered_tiff_preserves_planes_and_regenerates_channel_identifiers() {
    let mut d = Document::with_background("TIFF", Size::new(4, 1), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    d.layers[0].locks = Default::default();
    let mut surface = Surface::new(PixelFormat::GRAY8);
    surface.fill_rect(d.bounds(), &[0.5]);
    d.channels.push(AlphaChannel { spot: Some((Color::rgb(0.2, 0.6, 0.8), 0.0)), ..AlphaChannel::new("Ink", surface) });
    let out = export(&d, "x.tif", &ExportOptions { tiff_layers: true, ..Default::default() }).unwrap();
    assert!(!out.warnings.iter().any(|w| w.contains("not written to TIFF")));
    let resources = imagenor_codecs::tiff_photoshop_tags(&out.bytes).0.unwrap();
    let (resources, _) = imagenor_psd::tiff::resources_from_bytes(resources).unwrap();
    assert_eq!(resources.iter().find(|r| r.id == 1053).unwrap().data, 3u32.to_be_bytes());
    let back = import("x.tif", &out.bytes).unwrap().document;
    assert_eq!(back.channels, d.channels);
}
