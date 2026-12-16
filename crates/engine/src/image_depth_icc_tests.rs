#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}
#[test]
fn thirty_two_bit_export_keeps_colour_in_exr_and_png() {
    // #16562: converting an 8-bit sRGB document (133/200/40) to 32-bit must tag it linear sRGB
    // so EXR doesn't linearise a second time (0.23455 -> 0.04491), PNG embeds linear sRGB
    // instead of sRGB over linear samples, and non-ICC / web exports encode back to sRGB.
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    s.edit("paint", |doc, _| {
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[133.0 / 255.0, 200.0 / 255.0, 40.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let d = doc(&s);
    let icc = d.icc_profile.as_deref().expect("32-bit RGB document should carry a linear ICC profile");
    assert!(imagenor_cms::Profile::parse(icc).unwrap().same_colors(imagenor_cms::Builtin::LinearSrgb.profile()), "32-bit conversion should tag linear sRGB");

    // EXR export must hold the linear values once, not linearised twice.
    let exr = imagenor_io::export(d, "out.exr", &imagenor_io::ExportOptions::default()).unwrap();
    let exr_doc = imagenor_io::import("out.exr", &exr.bytes).unwrap().document;
    let exr_px = exr_doc.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in exr_px.iter().zip([0.23455f32, 0.57758, 0.02122]) {
        assert!((got - want).abs() < 1e-3, "EXR pixel {exr_px:?} vs {want}");
    }

    // PNG export embeds the linear sRGB profile alongside its 16-bit linear samples, not sRGB.
    let png = imagenor_io::export(d, "out.png", &imagenor_io::ExportOptions::default()).unwrap();
    let png_doc = imagenor_io::import("out.png", &png.bytes).unwrap().document;
    let png_icc = png_doc.icc_profile.as_deref().expect("PNG export should embed linear sRGB");
    assert!(
        imagenor_cms::Profile::parse(png_icc).unwrap().same_colors(imagenor_cms::Builtin::LinearSrgb.profile()),
        "PNG export of a 32-bit document must embed linear sRGB, not sRGB"
    );
    let png_px = png_doc.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in png_px.iter().zip([0.23455f32, 0.57758, 0.02122]) {
        assert!((got - want).abs() < 1e-3, "PNG pixel {png_px:?} vs {want}");
    }

    // Untagged / non-ICC export (BMP) converts from linear sRGB back to 8-bit sRGB 133/200/40.
    let bmp = imagenor_io::export(d, "out.bmp", &imagenor_io::ExportOptions::default()).unwrap();
    let bmp_doc = imagenor_io::import("out.bmp", &bmp.bytes).unwrap().document;
    let bmp_px = bmp_doc.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in bmp_px.iter().zip([133.0 / 255.0, 200.0 / 255.0, 40.0 / 255.0]) {
        assert!((got - want).abs() <= 1.5 / 255.0, "BMP pixel {bmp_px:?} vs {want}");
    }

    // Narrowing back to 8-bit restores the sRGB profile and 133/200/40 values.
    s.execute("image.mode.bits8", json!({})).unwrap();
    let d8 = doc(&s);
    let icc8 = d8.icc_profile.as_deref().expect("narrowed 8-bit document should carry sRGB");
    assert!(
        imagenor_cms::Profile::parse(icc8).unwrap().same_colors(imagenor_cms::Builtin::Srgb.profile()),
        "narrowing 32-bit linear sRGB back to 8-bit should tag sRGB"
    );
    let px8 = d8.layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in px8.iter().zip([133.0 / 255.0, 200.0 / 255.0, 40.0 / 255.0]) {
        assert!((got - want).abs() <= 0.6 / 255.0, "8-bit pixel {px8:?} vs {want}");
    }
}

#[test]
fn thirty_two_bit_respects_non_srgb_gray_and_already_linear_profiles() {
    // 1. ProPhoto RGB (gamma 1.8) widens using its own TRC (~0.289 for 128/255), not sRGB (0.216).
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 2, "height": 2, "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(imagenor_cms::Builtin::ProPhotoCompat.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let px = doc(&s).layers[0].surface().unwrap().pixel(0, 0);
    let want_prophoto = (128.0f32 / 255.0).powf(1.8);
    assert!((px[0] - want_prophoto).abs() < 2e-3, "ProPhoto 32-bit pixel {px:?} vs {want_prophoto}");

    // 2. sGray widens with its own sRGB TRC (~0.216 for 128/255, not Dot Gain ~0.302) and tags linear gray.
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 2, "height": 2, "mode": "grayscale", "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(imagenor_cms::Builtin::SGray.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[128.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let d = doc(&s);
    let g_icc = d.icc_profile.as_deref().expect("32-bit gray should carry linear gray ICC");
    assert!(imagenor_cms::Profile::parse(g_icc).unwrap().same_colors(imagenor_cms::builtin::linear_gray()));
    let gpx = d.layers[0].surface().unwrap().pixel(0, 0);
    assert!((gpx[0] - 0.2159).abs() < 2e-3, "sGray 32-bit pixel {gpx:?}");
    let exr = imagenor_io::export(d, "g.exr", &imagenor_io::ExportOptions::default()).unwrap();
    let exr_doc = imagenor_io::import("g.exr", &exr.bytes).unwrap().document;
    let exr_g = exr_doc.layers[0].surface().unwrap().pixel(0, 0)[0];
    assert!((exr_g - 0.2159).abs() < 2e-3, "gray EXR pixel {exr_g} should not linearise twice");

    // 3. An already-linear 16-bit RGB document widens to 32-bit without linearising a second time.
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 2, "height": 2, "depth": 16, "background": "white"})).unwrap();
    s.edit("setup", |doc, _| {
        doc.icc_profile = Some(imagenor_cms::Builtin::LinearSrgb.profile().to_bytes());
        doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 2, 2), &[0.25, 0.5, 0.75, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.bits32", json!({})).unwrap();
    let lpx = doc(&s).layers[0].surface().unwrap().pixel(0, 0);
    for (got, want) in lpx.iter().zip([0.25f32, 0.5, 0.75]) {
        assert!((got - want).abs() < 1e-3, "already-linear 16-bit -> 32-bit pixel {lpx:?} vs {want}");
    }
}

#[test]
fn per_channel_curves_linearize_and_p3_narrowing_preserves_appearance_and_channels() {
    use imagenor_cms::{Builtin, Curve, Intent, Profile, Transform};
    use imagenor_doc::{AlphaChannel, Color, PixelFormat};
    let mut profile = Builtin::DisplayP3.profile().clone();
    profile.trc = Some([Curve::Gamma(1.8), Curve::Gamma(2.2), Curve::Gamma(2.4)]);
    profile.description = "Original synthetic P3 curves".into();
    let profile = Profile::parse(&profile.with_encoded_bytes().to_bytes()).unwrap();
    let mut d = Document::with_background(
        "Per-channel ICC",
        Size::new(4, 4),
        ColorMode::Rgb,
        SampleType::U8,
        Color::rgba(64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0, 128.0 / 255.0),
    );
    d.icc_profile = Some(profile.to_bytes());
    let source = d.layers[0].surface().unwrap().pixel(0, 0);
    let mut alpha = Surface::new(PixelFormat { mode: ColorMode::Grayscale, sample: SampleType::U8, alpha: false });
    alpha.fill_rect(d.bounds(), &[0.25]);
    d.channels.push(AlphaChannel::new("Alpha", alpha));
    let original = d.clone();
    let mut s = Session::new();
    s.add_document(d, None);
    s.execute("image.mode.bits32", json!({})).unwrap();
    let widened = doc(&s);
    let wide = widened.layers[0].surface().unwrap().pixel(0, 0);
    // The serialized ICC's curves include its fixed-point quantization.
    let want: [f32; 3] = std::array::from_fn(|i| profile.trc.as_ref().unwrap()[i].eval64(f64::from(source[i])) as f32);
    for (a, b) in wide.iter().zip(want) {
        assert!((a - b).abs() < 2e-4, "{wide:?} vs {want:?}");
    }
    assert_eq!(wide[3], source[3]);
    assert!((widened.channels[0].surface.pixel(0, 0)[0] - 64.0 / 255.0).abs() < 1e-6, "alpha channels are not tone-corrected");
    let linear = Profile::parse(widened.icc_profile.as_ref().unwrap()).unwrap();
    assert!(linear.trc.as_ref().unwrap().iter().all(Curve::is_identity));
    let old_to_srgb = Transform::new(&profile, Builtin::Srgb.profile(), Intent::RelativeColorimetric, false).unwrap();
    let mut old = [0.0; 3];
    old_to_srgb.eval_fast(&source[..3], &mut old);
    s.execute("image.mode.bits8", json!({})).unwrap();
    let narrowed = doc(&s);
    let narrow = narrowed.layers[0].surface().unwrap().pixel(0, 0);
    let tag = Profile::parse(narrowed.icc_profile.as_ref().unwrap()).unwrap();
    assert!(tag.same_colors(Builtin::DisplayP3.profile()));
    let to_srgb = Transform::new(&tag, Builtin::Srgb.profile(), Intent::RelativeColorimetric, false).unwrap();
    let mut got = [0.0; 3];
    to_srgb.eval_fast(&narrow[..3], &mut got);
    for (a, b) in got.iter().zip(old.iter()) {
        assert!((a - b).abs() < 0.015, "{got:?} vs {old:?}");
    }
    assert!(s.undo());
    assert!(s.undo());
    assert_eq!(*doc(&s), original);
    assert!(s.redo());
    assert_eq!(doc(&s).depth, SampleType::F32);
}

#[test]
fn unsupported_rgb_transform_fails_without_editing_or_retagging() {
    use imagenor_cms::{Builtin, Profile};
    use imagenor_doc::Color;
    let mut profile = Builtin::Srgb.profile().clone();
    profile.matrix = None;
    profile.trc = None;
    profile.description = "Unsupported original synthetic RGB".into();
    let bytes = profile.with_encoded_bytes().to_bytes();
    assert!(Profile::parse(&bytes).is_ok(), "valid header, unsupported device transform");
    let mut d = Document::with_background("Unsupported ICC", Size::new(2, 2), ColorMode::Rgb, SampleType::U8, Color::rgba(0.2, 0.4, 0.6, 1.0));
    d.icc_profile = Some(bytes);
    let original = d.clone();
    let mut s = Session::new();
    s.add_document(d, None);
    let history = s.active().unwrap().history.past_len();
    assert!(s.execute("image.mode.bits32", json!({})).is_err());
    assert_eq!(*doc(&s), original);
    assert_eq!(s.active().unwrap().history.past_len(), history);
}
