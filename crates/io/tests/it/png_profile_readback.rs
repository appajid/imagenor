//! Complete PNG readback: never strip iCCP to make a pixel assertion pass.
use imagenor_cms::Builtin;
use imagenor_codecs::{ChannelLayout, EncodeOptions, Format, Image, PngCompression, SampleType, decode, encode};
use imagenor_io::{ExportOptions, export, import};

fn image(layout: ChannelLayout, sample: SampleType, profile: Builtin) -> Image {
    let (w, h) = (64, 48);
    let samples: Vec<u8> = (0..w * h * layout.channels()).map(|i| ((i * 13 + i / 17) % 256) as u8).collect();
    let mut image = Image::from_u8(w as u32, h as u32, layout, samples).unwrap().convert(layout, sample);
    image.icc = Some(profile.profile().to_bytes().to_vec());
    image.meta.dpi = Some((300.0, 300.0));
    image
}

#[test]
fn rgb_and_gray_icc_profiles_read_back_at_both_depths_and_all_compressions() {
    for (profile, layouts) in [
        (Builtin::DisplayP3, [ChannelLayout::Rgb, ChannelLayout::Rgba]),
        (Builtin::Srgb, [ChannelLayout::Rgb, ChannelLayout::Rgba]),
        (Builtin::ProPhotoCompat, [ChannelLayout::Rgb, ChannelLayout::Rgba]),
        (Builtin::AdobeRgbCompat, [ChannelLayout::Rgb, ChannelLayout::Rgba]),
        (Builtin::LinearSrgb, [ChannelLayout::Rgb, ChannelLayout::Rgba]),
        (Builtin::GrayGamma22, [ChannelLayout::Gray, ChannelLayout::GrayA]),
        (Builtin::SGray, [ChannelLayout::Gray, ChannelLayout::GrayA]),
    ] {
        for layout in layouts {
            for sample in [SampleType::U8, SampleType::U16] {
                let source = image(layout, sample, profile);
                for compression in [PngCompression::None, PngCompression::Fast, PngCompression::Default, PngCompression::Best] {
                    for interlaced in [false, true] {
                        let options = EncodeOptions { png_compression: compression, png_interlaced: interlaced, ..Default::default() };
                        let bytes = encode(&source, Format::Png, &options).unwrap();
                        let back = decode(&bytes).unwrap();
                        assert_eq!(back.icc, source.icc, "{profile:?} {layout:?} {sample:?} {compression:?} Adam7={interlaced}");
                        assert_eq!(back.sample_type(), sample);
                        assert_eq!(back.layout(), layout);
                        assert_eq!(back.data(), source.data(), "decoded samples must be exact");
                        assert_eq!(back.meta.dpi, source.meta.dpi);
                        let doc = import("profile.png", &bytes).unwrap().document;
                        assert_eq!(doc.icc_profile.as_deref().map(|p| p.as_slice()), source.icc.as_deref());
                    }
                }
            }
        }
    }
}

#[test]
fn display_p3_survives_png_native_document_and_png_resave() {
    for sample in [SampleType::U8, SampleType::U16] {
        let source = image(ChannelLayout::Rgb, sample, Builtin::DisplayP3);
        let bytes = encode(&source, Format::Png, &EncodeOptions::default()).unwrap();
        let opened = import("display-p3.png", &bytes).unwrap();
        let native = export(&opened.document, "ignr", &ExportOptions::default()).unwrap();
        let reopened = import("display-p3.ignr", &native.bytes).unwrap();
        let saved = export(&reopened.document, "png", &ExportOptions::default()).unwrap();
        let back = decode(&saved.bytes).unwrap();
        assert_eq!(back.icc, source.icc);
        assert_eq!(back.convert(source.layout(), sample).data(), source.data());
        assert_eq!(back.meta.dpi, source.meta.dpi);
    }
}
