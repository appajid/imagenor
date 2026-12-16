//! Profile and CMYK plate preservation around upstream #8877's marker repair.
use imagenor_color::{Color, ColorMode, PixelFormat, SampleType};
use imagenor_doc::{AlphaChannel, Document, Layer, LayerContent, Size};
use imagenor_io::{ExportOptions, export, import};
use imagenor_psd::{PsdFile, resources::ids};
use imagenor_raster::Surface;
use std::sync::Arc;

#[test]
fn opaque_cmyk_saves_keep_their_icc_alpha_and_spot_with_stale_markers() {
    for (depth, marker) in [(SampleType::U8, *b"MTrn"), (SampleType::U8, *b"Mtrn"), (SampleType::U16, *b"Mt16"), (SampleType::F32, *b"Mt32")] {
        for compatibility in [true, false] {
            let mut doc = Document::new("CMYK alpha", Size::new(8, 4), ColorMode::Cmyk, depth);
            let bounds = doc.bounds();
            let mut surface = Surface::new(doc.pixel_format());
            surface.fill_rect(bounds, &[0.2, 0.6, 0.8, 0.1, 1.0]);
            doc.layers.push(Layer::new("Inks", LayerContent::Raster(surface)));
            let profile = imagenor_cms::bundled::find("gracol-2013-crpc6").unwrap();
            doc.icc_profile = Some(Arc::new(profile.bytes.to_vec()));
            let mut alpha = Surface::new(PixelFormat::new(ColorMode::Grayscale, depth, false));
            alpha.fill_rect(bounds, &[0.35]);
            doc.channels.push(AlphaChannel::new("Selection", alpha));
            let mut plate = Surface::new(PixelFormat::new(ColorMode::Grayscale, depth, false));
            plate.fill_rect(bounds, &[0.7]);
            doc.channels.push(AlphaChannel { spot: Some((Color::rgb(0.1, 0.6, 0.7), 0.5)), ..AlphaChannel::new("Authorised ink", plate) });
            doc.metadata.psd_global_blocks.push((*b"8BIM", marker, Arc::new(Vec::new())));
            let before = doc.clone();
            let options = ExportOptions { psd_maximize_compatibility: compatibility, ..Default::default() };
            let bytes = export(&doc, "inks.psd", &options).unwrap().bytes;
            let file = PsdFile::from_bytes(&bytes).unwrap();
            assert_eq!(file.header.channels, 6, "four process inks plus two named channels");
            assert!(!file.merged_has_alpha());
            assert!(!file.global_blocks.iter().any(|b| b.is_merged_transparency_marker()));
            assert_eq!(file.resource(ids::ICC_PROFILE).unwrap().data, profile.bytes);
            let back = import("inks.psd", &bytes).unwrap().document;
            assert_eq!(back.channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Selection", "Authorised ink"]);
            assert!(back.channels[0].spot.is_none());
            assert!(back.channels[1].spot.is_some());
            assert_eq!(back.icc_profile, doc.icc_profile);
            let reopened_inks = back.layers[0].surface().unwrap().read_region(bounds);
            let original_inks = doc.layers[0].surface().unwrap().read_region(bounds);
            assert_eq!(reopened_inks.len(), original_inks.len());
            for (a, b) in reopened_inks.iter().zip(original_inks) {
                assert!((a - b).abs() <= 1.0 / 255.0, "native process inks stay unchanged");
            }
            for (saved, original) in back.channels.iter().zip(&doc.channels) {
                for (a, b) in saved.surface.read_region(bounds).iter().zip(original.surface.read_region(bounds)) {
                    assert!((a - b).abs() <= 1.0 / 255.0, "{depth:?} compatibility={compatibility}: {a} vs {b}");
                }
            }
            assert_eq!(doc, before, "export leaves source data unchanged");
        }
    }
}
