//! ICC and native ink preservation across the TIFF extra-channel backport.
use imagenor_codecs::{self as codecs, TiffCompression};
use imagenor_color::{Color, ColorMode, PixelFormat, SampleType};
use imagenor_doc::{AlphaChannel, Document, Layer, LayerContent};
use imagenor_geom::Size;
use imagenor_io::{ExportOptions, export, import};
use imagenor_psd::{
    ImageResource,
    tiff::{resources_from_bytes, resources_to_bytes},
};
use imagenor_raster::Surface;
use std::sync::Arc;

fn document(profile: &str, depth: SampleType) -> Document {
    let mut doc = Document::new("Inks", Size::new(4, 1), ColorMode::Cmyk, depth);
    doc.icc_profile = Some(Arc::new(imagenor_cms::bundled::find(profile).unwrap().bytes.to_vec()));
    let mut color = Surface::new(doc.pixel_format());
    color.write_region(doc.bounds(), &[0.2, 0.4, 0.6, 0.8, 1.0].repeat(4));
    doc.layers.push(Layer::new("Native inks", LayerContent::Raster(color)));
    let channel = |name| {
        let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, depth, false));
        surface.write_region(doc.bounds(), &[1.0, 0.25, 0.75, 0.0]);
        AlphaChannel::new(name, surface)
    };
    let mut spot = channel("स्याही رنگ");
    spot.spot = Some((Color { mode: ColorMode::Lab, c: [0.6, 0.2, 0.9, 0.0], alpha: 1.0 }, 0.5));
    let alpha = channel("নির্বাচন");
    let quick = channel("Quick Mask");
    doc.channels.extend([spot, alpha]);
    doc.quick_mask = Some(quick);
    doc
}

fn options(layers: bool) -> ExportOptions {
    ExportOptions { tiff_layers: layers, ..Default::default() }
}

#[test]
fn cmyk_tiff_channels_keep_native_inks_profiles_and_lab_alternates() {
    for profile in ["gracol-2013-crpc6", "swop-2013-c3-crpc5"] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let doc = document(profile, depth);
            let before = doc.clone();
            for layers in [false, true] {
                for compression in [TiffCompression::None, TiffCompression::Lzw, TiffCompression::Deflate, TiffCompression::PackBits] {
                    for embed_icc in [false, true] {
                        let mut opts = options(layers);
                        opts.encode.tiff_compression = compression;
                        opts.encode.embed_icc = embed_icc;
                        let bytes = export(&doc, "inks.tif", &opts).unwrap().bytes;
                        let image = codecs::decode(&bytes).unwrap();
                        assert!(image.layout().is_cmyk());
                        assert!(!image.layout().has_alpha());
                        assert_eq!(image.meta.extra_samples.len(), 3);
                        assert_eq!(image.icc.as_deref(), if embed_icc { doc.icc_profile.as_deref().map(Vec::as_slice) } else { None });
                        let source = doc.layers[0].surface().unwrap().read_region(doc.bounds());
                        for x in 0..4 {
                            for c in 0..4 {
                                assert!((image.get(x, 0, c) - source[x as usize * 5 + c]).abs() < 0.00002);
                            }
                        }
                        let back = import("inks.tif", &bytes).unwrap().document;
                        assert_eq!(back.icc_profile, if embed_icc { doc.icc_profile.clone() } else { None });
                        assert_eq!(back.channels.len(), 2);
                        for (a, b) in back.channels.iter().zip(&doc.channels) {
                            assert_eq!(a.name, b.name);
                            assert_eq!(a.surface.to_interleaved(back.bounds()), b.surface.to_interleaved(doc.bounds()));
                        }
                        let (ink, solidity) = back.channels[0].spot.unwrap();
                        assert_eq!(ink.mode, ColorMode::Lab);
                        for (a, b) in ink.c.into_iter().zip(doc.channels[0].spot.unwrap().0.c) {
                            assert!((a - b).abs() < 0.0001);
                        }
                        assert_eq!(solidity, 0.5);
                        assert_eq!(
                            back.quick_mask.as_ref().unwrap().surface.to_interleaved(back.bounds()),
                            doc.quick_mask.as_ref().unwrap().surface.to_interleaved(doc.bounds())
                        );
                    }
                }
            }
            assert_eq!(doc, before, "export does not mutate the source");
        }
    }
}

#[test]
fn flat_and_layered_tiff_device_cmyk_spot_colours_use_the_embedded_profile() {
    for profile in ["gracol-2013-crpc6", "swop-2013-c3-crpc5"] {
        let doc = document(profile, SampleType::U8);
        for layers in [false, true] {
            for alternate in [false, true] {
                let mut image = codecs::decode(&export(&doc, "x.tif", &options(layers)).unwrap().bytes).unwrap();
                let (mut resources, _) = resources_from_bytes(image.meta.photoshop_resources.as_ref().unwrap()).unwrap();
                let values = [52428u16, 26214, 13107, 58982];
                let mut encoded = 2u16.to_be_bytes().to_vec();
                encoded.extend(values.into_iter().flat_map(u16::to_be_bytes));
                let info = &mut resources.iter_mut().find(|r| r.id == 1077).unwrap().data;
                info[4..14].copy_from_slice(&encoded);
                if alternate {
                    info[4..6].copy_from_slice(&9u16.to_be_bytes());
                    let mut alt = vec![0, 1, 0, 1];
                    alt.extend(3u32.to_be_bytes());
                    alt.extend(&encoded);
                    resources.push(ImageResource::new(1067, alt));
                }
                image.meta.photoshop_resources = Some(resources_to_bytes(&resources).unwrap());
                let bytes = codecs::encode(&image, codecs::Format::Tiff, &Default::default()).unwrap();
                let back = import("x.tif", &bytes).unwrap().document;
                let color = Color { mode: ColorMode::Cmyk, c: values.map(|v| 1.0 - f32::from(v) / 65535.0), alpha: 1.0 };
                let space = imagenor_compose::cmyk_space(&doc);
                let expected = imagenor_color::convert::with_cmyk_space(space.as_ref(), || color.to_rgb());
                let factory = imagenor_color::convert::with_cmyk_space(None, || color.to_rgb());
                assert_ne!(expected, factory);
                assert_eq!(back.channels[0].spot.unwrap().0.to_rgb(), expected, "{profile} {layers} {alternate}");
            }
        }
    }
}

#[test]
fn a_tiff_without_identifiers_never_uses_the_legacy_straight_psd_rule() {
    let doc = document("gracol-2013-crpc6", SampleType::U8);
    let mut image = codecs::decode(&export(&doc, "x.tif", &options(true)).unwrap().bytes).unwrap();
    let (mut resources, _) = resources_from_bytes(image.meta.photoshop_resources.as_ref().unwrap()).unwrap();
    // The current inherited writer uses the historical VersionInfo strings recognised by
    // PSD migration. In a TIFF these must not change the spot plane's interpretation.
    assert!(resources.iter().any(|r| r.id == 1057));
    resources.retain(|r| r.id != 1053);
    image.meta.photoshop_resources = Some(resources_to_bytes(&resources).unwrap());
    let bytes = codecs::encode(&image, codecs::Format::Tiff, &Default::default()).unwrap();
    let back = import("legacy-header.tif", &bytes).unwrap().document;
    assert_eq!(back.channels[0].surface.to_interleaved(doc.bounds()), doc.channels[0].surface.to_interleaved(doc.bounds()));
}

#[test]
fn tiff_channel_names_fall_back_to_mac_roman_without_unicode() {
    let doc = document("gracol-2013-crpc6", SampleType::U8);
    for layers in [false, true] {
        let mut image = codecs::decode(&export(&doc, "x.tif", &options(layers)).unwrap().bytes).unwrap();
        let (mut resources, _) = resources_from_bytes(image.meta.photoshop_resources.as_ref().unwrap()).unwrap();
        resources.retain(|r| r.id != 1045);
        resources.iter_mut().find(|r| r.id == 1006).unwrap().data = vec![4, b'C', b'a', b'f', 0x8e, 1, b'A', 1, b'Q'];
        image.meta.photoshop_resources = Some(resources_to_bytes(&resources).unwrap());
        let bytes = codecs::encode(&image, codecs::Format::Tiff, &Default::default()).unwrap();
        assert_eq!(import("names.tif", &bytes).unwrap().document.channels[0].name, "Café");
    }
}

#[test]
fn cmyk_spot_export_uses_the_source_document_profile_even_without_icc_embedding() {
    for profile in ["gracol-2013-crpc6", "swop-2013-c3-crpc5"] {
        let mut doc = document(profile, SampleType::U8);
        let ink = Color { mode: ColorMode::Cmyk, c: [0.2, 0.4, 0.6, 0.1], alpha: 1.0 };
        doc.channels[0].spot = Some((ink, 0.5));
        let space = imagenor_compose::cmyk_space(&doc);
        let expected = imagenor_color::convert::with_cmyk_space(space.as_ref(), || ink.to_rgb());
        let factory = imagenor_color::convert::with_cmyk_space(None, || ink.to_rgb());
        assert_ne!(expected, factory);
        for layers in [false, true] {
            for embed_icc in [false, true] {
                let mut opts = options(layers);
                opts.encode.embed_icc = embed_icc;
                let back = import("x.tif", &export(&doc, "x.tif", &opts).unwrap().bytes).unwrap().document;
                let actual = back.channels[0].spot.unwrap().0.to_rgb();
                for (a, b) in actual.into_iter().zip(expected) {
                    assert!((a - b).abs() <= 1.0 / 65535.0, "{profile} {layers} {embed_icc}: {actual:?} vs {expected:?}");
                }
            }
        }
    }
}

#[test]
fn transparency_does_not_shift_tiff_alternate_ink_identifiers() {
    let doc = document("gracol-2013-crpc6", SampleType::U8);
    for layers in [false, true] {
        for alpha_identifier in [false, true] {
            let old = codecs::decode(&export(&doc, "x.tif", &options(layers)).unwrap().bytes).unwrap();
            let data = old.data().as_chunks::<4>().0.iter().flat_map(|p| p.iter().copied().chain([128])).collect();
            let mut image = codecs::Image::from_raw(4, 1, codecs::ChannelLayout::CmykA, codecs::SampleType::U8, data).unwrap();
            image.icc = old.icc;
            image.meta = old.meta;
            let (mut resources, _) = resources_from_bytes(image.meta.photoshop_resources.as_ref().unwrap()).unwrap();
            let value = [52428u16, 26214, 13107, 58982];
            let mut encoded = 2u16.to_be_bytes().to_vec();
            encoded.extend(value.into_iter().flat_map(u16::to_be_bytes));
            let mut alternate = vec![0, 1, 0, 1];
            alternate.extend(3u32.to_be_bytes());
            alternate.extend(&encoded);
            resources.push(ImageResource::new(1067, alternate));
            let info = &mut resources.iter_mut().find(|r| r.id == 1077).unwrap().data;
            info[4..6].copy_from_slice(&9u16.to_be_bytes());
            info.splice(4..4, [0, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 100, 1]);
            let mut name = 12u32.to_be_bytes().to_vec();
            name.extend("Transparency".encode_utf16().flat_map(u16::to_be_bytes));
            resources.iter_mut().find(|r| r.id == 1045).unwrap().data.splice(0..0, name);
            if alpha_identifier {
                resources.iter_mut().find(|r| r.id == 1053).unwrap().data.splice(0..0, [0; 4]);
            }
            image.meta.photoshop_resources = Some(resources_to_bytes(&resources).unwrap());
            if let Some(bytes) = &mut image.meta.photoshop_layers {
                let (mut isd, _) = imagenor_psd::tiff::ImageSourceData::from_bytes(bytes).unwrap();
                isd.global_blocks.insert(0, imagenor_psd::TaggedBlock::new(*b"MTrn", Vec::new()));
                *bytes = isd.to_bytes(isd.byte_order).unwrap().0;
            }
            let encoded = codecs::encode(&image, codecs::Format::Tiff, &Default::default()).unwrap();
            let back = import("transparency.tif", &encoded).unwrap().document;
            assert_eq!(back.channels.len(), 2);
            assert_eq!(back.channels[0].surface.to_interleaved(doc.bounds()), doc.channels[0].surface.to_interleaved(doc.bounds()));
            let color = Color { mode: ColorMode::Cmyk, c: value.map(|v| 1.0 - f32::from(v) / 65535.0), alpha: 1.0 };
            let space = imagenor_compose::cmyk_space(&doc);
            let expected = imagenor_color::convert::with_cmyk_space(space.as_ref(), || color.to_rgb());
            assert_eq!(back.channels[0].spot.unwrap().0.to_rgb(), expected, "layers={layers} transparency-id={alpha_identifier}");
        }
    }
}
