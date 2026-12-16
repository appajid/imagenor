//! Local adaptation of #17195; expected colours come from our own ICC engine.
use super::*;
use imagenor_doc::Size;
use imagenor_geom::Rect;

fn document(mode: ColorMode, depth: SampleType) -> Document {
    let mut d = Document::new("Untagged", Size::new(8, 4), mode, depth);
    let mut surf = Surface::new(d.pixel_format());
    let px: &[f32] = match mode {
        ColorMode::Grayscale => &[0.31, 0.7],
        ColorMode::Cmyk => &[0.2, 0.6, 0.8, 0.1, 1.0],
        _ => &[0.78, 0.16, 0.24, 0.7],
    };
    surf.fill_rect(d.bounds(), px);
    d.layers.push(Layer::new("Samples", LayerContent::Raster(surf)));
    d
}

fn pixels(d: &Document) -> Vec<f32> {
    d.layers[0].surface().unwrap().read_region(d.bounds())
}
fn session(d: Document) -> Session {
    let mut s = Session::new();
    s.add_document(d, None);
    s.execute("edit.colorSettings", json!({"workingRgb":"prophoto-compat","workingGray":"gray-gamma-2.2","monitorProfile":"srgb"})).unwrap();
    s
}

#[test]
fn untagged_rgb_and_gray_display_matches_explicit_assignment_at_every_depth() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let doc = document(mode, depth);
            let before = doc.clone();
            let s = session(doc.clone());
            let mut tagged = doc.clone();
            tagged.icc_profile = Some(s.color.working(mode).to_bytes());
            let composite = imagenor_compose::flatten(&doc);
            let shown = s.color.canvas_display(&doc).unwrap().to_rgba8(&composite);
            let expected = s.color.canvas_display(&tagged).unwrap().to_rgba8(&composite);
            assert_eq!(shown.pixels, expected.pixels, "{mode:?} {depth:?}");
            assert_eq!(doc, before, "display never assigns a profile or edits samples");
        }
    }
}

#[test]
fn changing_working_space_rekeys_untagged_but_reuses_tagged_display() {
    let doc = document(ColorMode::Rgb, SampleType::U8);
    let mut s = session(doc.clone());
    let first = s.color.canvas_display(&doc).unwrap();
    assert!(Arc::ptr_eq(&first, &s.color.canvas_display(&doc).unwrap()));
    let mut tagged = doc.clone();
    tagged.icc_profile = Some(Builtin::DisplayP3.profile().to_bytes());
    let tagged_display = s.color.canvas_display(&tagged).unwrap();
    let original = s.active().unwrap().doc.clone();
    s.execute("edit.colorSettings", json!({"workingRgb":"adobe-rgb-compat"})).unwrap();
    let changed = s.color.canvas_display(&doc).unwrap();
    assert_ne!(first.key, changed.key);
    assert!(!Arc::ptr_eq(&first, &changed));
    assert!(Arc::ptr_eq(&tagged_display, &s.color.canvas_display(&tagged).unwrap()));
    assert!(Arc::ptr_eq(&original, &s.active().unwrap().doc));
}

#[test]
fn profile_conversion_and_cmyk_mode_use_the_selected_rgb_source() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for destination in ["gray-gamma-2.2", "gracol-2013-crpc6"] {
            let doc = document(ColorMode::Rgb, depth);
            let mut s = session(doc.clone());
            // Use the actual working-profile tables. Serialising and reparsing an ICC
            // quantises its fixed-point coefficients and can differ by a 16-bit code.
            let source = s.color.working(ColorMode::Rgb);
            let target = s.color.resolve(destination, None, None).unwrap();
            let transform = Transform::new(&source, &target, s.color.settings.intent(), s.color.settings.bpc).unwrap();
            let expected = convert_surface(
                doc.layers[0].surface().unwrap(),
                ColorMode::Rgb,
                PixelFormat::new(space_mode(target.color_space).unwrap(), depth, true),
                &transform,
            )
            .read_region(doc.bounds());
            s.execute("edit.convertToProfile", json!({"profile": destination})).unwrap();
            assert_eq!(pixels(&s.active().unwrap().doc), expected);
            assert_eq!(s.active().unwrap().doc.icc_profile, Some(target.to_bytes()));
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(pixels(&s.active().unwrap().doc), pixels(&doc));
            assert!(s.active().unwrap().doc.icc_profile.is_none());
            s.execute("edit.redo", json!({})).unwrap();
            assert_eq!(pixels(&s.active().unwrap().doc), expected);
        }
        let doc = document(ColorMode::Rgb, depth);
        let mut s = session(doc.clone());
        let transform =
            Transform::new(&s.color.working(ColorMode::Rgb), &s.color.working(ColorMode::Cmyk), s.color.settings.intent(), s.color.settings.bpc).unwrap();
        let expected = convert_surface(doc.layers[0].surface().unwrap(), ColorMode::Rgb, PixelFormat::new(ColorMode::Cmyk, depth, true), &transform)
            .read_region(doc.bounds());
        s.execute("image.mode.cmyk", json!({})).unwrap();
        assert_eq!(pixels(&s.active().unwrap().doc), expected);
    }
}

#[test]
fn converting_to_working_tags_without_changing_samples_including_hdr() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let mut d = document(mode, depth);
            if mode == ColorMode::Rgb && depth == SampleType::F32 {
                let r = d.bounds();
                d.layers[0].surface_mut().unwrap().fill_rect(r, &[-0.1, 1.7, 0.4, 0.7]);
            }
            let s = session(d.clone());
            let before = pixels(&d);
            s.color.resolve_open(&mut d, "convert").unwrap();
            assert_eq!(pixels(&d), before);
            assert_eq!(d.icc_profile, Some(s.color.working(mode).to_bytes()));
        }
    }
}

#[test]
fn profile_info_reports_working_space_and_embedded_profile_wins() {
    let mut s = session(document(ColorMode::Rgb, SampleType::U8));
    let info = s.execute("edit.profileInfo", json!({})).unwrap();
    assert_eq!(info["profile"]["description"], s.color.working(ColorMode::Rgb).description);
    assert_eq!(info["profile"]["embedded"], false);
    s.execute("edit.assignProfile", json!({"profile":"display-p3"})).unwrap();
    assert_eq!(s.execute("edit.profileInfo", json!({})).unwrap()["profile"]["description"], Builtin::DisplayP3.profile().description);
}

#[test]
fn tagged_and_untagged_cmyk_keep_their_existing_interpretation() {
    let mut d = document(ColorMode::Cmyk, SampleType::U8);
    let mut s = session(d.clone());
    let old = s.color.canvas_display(&d).unwrap();
    s.execute("edit.colorSettings", json!({"workingCmyk":"gracol-2013-crpc6"})).unwrap();
    assert!(Arc::ptr_eq(&old, &s.color.canvas_display(&d).unwrap()));
    assert_eq!(s.color.document_profile(&d).content_hash(), working_profile(ColorMode::Cmyk).content_hash());
    d.icc_profile = Some(resolve_profile("swop-2013-c3-crpc5", None, None).unwrap().to_bytes());
    assert_eq!(s.color.document_profile(&d).to_bytes(), d.icc_profile.clone().unwrap());
}

#[test]
fn layer_copy_into_untagged_destination_uses_its_working_space() {
    let destination = document(ColorMode::Rgb, SampleType::U16);
    let s = session(destination.clone());
    let mut source = document(ColorMode::Rgb, SampleType::U16);
    source.icc_profile = Some(Builtin::Srgb.profile().to_bytes());
    let mut expected = source.clone();
    convert_document(&mut expected, &s.color.working(ColorMode::Rgb), s.color.settings.intent(), s.color.settings.bpc).unwrap();
    crate::layer_copy_cmds::adapt_copies(&s, &mut source, &destination).unwrap();
    assert_eq!(pixels(&source), pixels(&expected));
}

#[test]
fn gamut_warning_and_colour_range_match_explicit_working_assignment() {
    let mut d = document(ColorMode::Rgb, SampleType::U8);
    d.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[1.0, 0.0, 0.0, 1.0]);
    d.layers[0].surface_mut().unwrap().fill_rect(Rect::new(4, 0, 8, 4), &[0.5, 0.5, 0.5, 1.0]);
    let mut s = session(d.clone());
    let mut tagged = d.clone();
    tagged.icc_profile = Some(s.color.working(ColorMode::Rgb).to_bytes());
    let setup = s.color.proof(d.id).setup;
    let expected = gamut_mask(&tagged, &setup, 0.01).unwrap();
    assert!(expected.1 > 0, "fixture has out-of-gamut pixels");
    assert_eq!(s.color.gamut_mask(&d, &setup, 0.01).unwrap(), expected);
    let out = s.execute("view.gamutWarning", json!({"on":true,"threshold":0.01})).unwrap();
    assert_eq!(out["outOfGamut"], expected.1);
    s.execute("select.colorRange", json!({"select":"outOfGamut"})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    let values = selection.read_region(Rect::new(0, 0, 8, 4));
    assert_eq!(values, expected.0.iter().map(|v| f32::from(*v) / 255.0).collect::<Vec<_>>());
}

#[test]
fn custom_working_profiles_survive_float_depth_crossings() {
    for mode in [ColorMode::Rgb, ColorMode::Grayscale] {
        for depth in [SampleType::U8, SampleType::U16] {
            let original = document(mode, depth);
            let mut s = session(original.clone());
            let before = s.color.canvas_display(&original).unwrap().to_rgba8(&imagenor_compose::flatten(&original)).pixels;
            s.execute("image.mode.bits32", json!({})).unwrap();
            let linear = &s.active().unwrap().doc;
            let profile = profile_from_bytes(linear.icc_profile.as_ref().unwrap()).unwrap();
            if mode == ColorMode::Rgb {
                assert!(profile.trc.as_ref().unwrap().iter().all(imagenor_cms::Curve::is_identity));
            } else {
                assert!(profile.gray_trc.as_ref().unwrap().is_identity());
            }
            let after = s.color.canvas_display(linear).unwrap().to_rgba8(&imagenor_compose::flatten(linear)).pixels;
            assert!(before.iter().zip(after).all(|(a, b)| a.abs_diff(b) <= 2), "{mode:?} {depth:?}: appearance survives linearisation");
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(pixels(&s.active().unwrap().doc), pixels(&original));
            assert!(s.active().unwrap().doc.icc_profile.is_none());
        }
        let original = document(mode, SampleType::F32);
        let mut s = session(original.clone());
        s.execute("image.mode.bits16", json!({})).unwrap();
        let narrowed = &s.active().unwrap().doc;
        assert_eq!(narrowed.icc_profile, Some(s.color.working(mode).to_bytes()));
        assert!(pixels(narrowed).iter().zip(pixels(&original)).all(|(a, b)| (a - b).abs() <= 1.0 / 65535.0));
    }
}
