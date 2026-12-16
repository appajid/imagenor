//! Local adaptations of upstream #19312, #16653 and #9246.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use imagenor_doc::{AlphaChannel, Artboard, ArtboardBackground, Size};
use imagenor_geom::Rect;

fn session(mode: ColorMode, depth: SampleType, board: bool) -> Session {
    let mut doc = Document::with_background("ICC inks", Size::new(8, 4), mode, depth, Color::rgba(0.4, 0.2, 0.6, 1.0));
    doc.icc_profile = None;
    doc.layers[0].locks = Default::default();
    if board {
        let mut layer = Layer::group("Board", std::mem::take(&mut doc.layers));
        if let LayerContent::Group(group) = &mut layer.content {
            group.artboard = Some(Artboard { rect: doc.bounds(), background: ArtboardBackground::Transparent, preset: String::new() });
        }
        doc.layers.push(layer);
    }
    let mut s = Session::new();
    s.add_document(doc, None);
    s
}

fn export(s: &mut Session, board: bool, format: &str, extra: Value) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let mut params = json!({"dir":dir.path(), "format":format});
    for (k, v) in extra.as_object().unwrap() {
        params[k] = v.clone();
    }
    let out = s.execute(if board { "file.export.artboardsToFiles" } else { "file.export.layersToFiles" }, params).unwrap();
    assert_eq!(out["files"].as_array().unwrap().len(), 1);
    std::fs::read(out["files"][0].as_str().unwrap()).unwrap()
}

fn profile(bytes: &[u8], format: &str) -> Option<Arc<Vec<u8>>> {
    if matches!(format, "psd" | "psb") {
        imagenor_io::import(&format!("out.{format}"), bytes).unwrap().document.icc_profile
    } else {
        imagenor_codecs::decode(bytes).unwrap().icc.map(Arc::new)
    }
}

#[test]
fn artboards_embed_working_profiles_and_preserve_tagged_rgb_gray() {
    for (mode, key, working, own) in
        [(ColorMode::Rgb, "workingRgb", "prophoto-compat", "display-p3"), (ColorMode::Grayscale, "workingGray", "gray-gamma-2.2", "sgray")]
    {
        for depth in [SampleType::U8, SampleType::U16] {
            let mut s = session(mode, depth, true);
            let mut settings = json!({});
            settings[key] = json!(working);
            s.execute("edit.colorSettings", settings).unwrap();
            let expected = s.color.working(mode).to_bytes();
            let original = s.active().unwrap().doc.clone();
            let before = (*original).clone();
            let formats: &[&str] = if mode == ColorMode::Rgb { &["png", "jpg", "tif", "webp", "psd", "psb"] } else { &["png", "jpg", "tif", "psd", "psb"] };
            for &format in formats {
                let on = export(&mut s, true, format, json!({"iccProfile":true}));
                let off = export(&mut s, true, format, json!({"iccProfile":false}));
                assert!(profile(&on, format).as_deref() == Some(expected.as_ref()), "ICC mismatch: {mode:?} {depth:?} {format}");
                assert!(profile(&off, format).is_none(), "{mode:?} {format}: off");
                if !matches!(format, "psd" | "psb") {
                    assert_eq!(imagenor_codecs::decode(&on).unwrap().data(), imagenor_codecs::decode(&off).unwrap().data(), "tagging never converts samples");
                }
            }
            for format in ["psd", "psb"] {
                assert!(profile(&export(&mut s, true, format, json!({})), format).is_none(), "unset retains untagged layered behavior");
            }
            assert!(Arc::ptr_eq(&original, &s.active().unwrap().doc));
            assert_eq!(*s.active().unwrap().doc, before);
            s.execute("edit.assignProfile", json!({"profile":own})).unwrap();
            let own = s.active().unwrap().doc.icc_profile.clone();
            for &format in formats {
                assert!(profile(&export(&mut s, true, format, json!({"iccProfile":true})), format) == own, "own profile wins: {format}");
            }
        }
    }
}

#[test]
fn artboards_working_gray_webp_matches_explicit_assignment_before_rgb_expansion() {
    let mut s = session(ColorMode::Grayscale, SampleType::U8, true);
    s.execute("edit.colorSettings", json!({"workingGray":"gray-gamma-2.2"})).unwrap();
    let original = s.active().unwrap().doc.clone();
    let legacy = imagenor_codecs::decode(&export(&mut s, true, "webp", json!({}))).unwrap();
    let output = imagenor_codecs::decode(&export(&mut s, true, "webp", json!({"iccProfile":true}))).unwrap();
    assert_ne!(output.data(), legacy.data(), "working Gray must actually affect the RGB output");
    assert!(output.layout().is_rgb());
    assert!(output.icc.is_none(), "a Gray profile must not describe expanded RGB samples");
    assert!(Arc::ptr_eq(&original, &s.active().unwrap().doc));
    s.execute("edit.assignProfile", json!({"profile":"gray-gamma-2.2"})).unwrap();
    let reference = imagenor_codecs::decode(&export(&mut s, true, "webp", json!({"iccProfile":true}))).unwrap();
    assert_eq!(output.data(), reference.data());
    assert_eq!(output.icc, reference.icc);
}

#[test]
fn denied_artboard_or_cmyk_layer_profile_read_keeps_float_and_writes_nothing() {
    fn deny(id: &str, p: &Value) -> crate::Result<()> {
        if id == "edit.profileInfo" && p["profile"].as_str().is_some_and(|p| p.ends_with("blocked-batch.icc")) {
            return Err(EngineError::Other("denied batch working profile".into()));
        }
        Ok(())
    }
    for (board, mode, key) in [(true, ColorMode::Rgb, "workingRgb"), (false, ColorMode::Cmyk, "workingCmyk")] {
        let mut s = session(mode, SampleType::U8, board);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blocked-batch.icc");
        std::fs::write(&path, s.color.working(mode).to_bytes().as_slice()).unwrap();
        let mut settings = json!({});
        settings[key] = json!(path);
        s.execute("edit.colorSettings", settings).unwrap();
        let layer = if board { s.active().unwrap().doc.layers[0].children().unwrap()[0].id } else { s.active().unwrap().doc.layers[0].id };
        s.execute("layer.select", json!({"layer":layer.0})).unwrap();
        s.execute("select.rect", json!({"x":0,"y":0,"width":2,"height":2})).unwrap();
        s.execute("select.float", json!({"dx":2})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        let rev = s.active().unwrap().revision;
        let output = tempfile::tempdir().unwrap();
        let _scope = crate::jobs::render_authorization_scope(Some(deny));
        for format in if board { &[".PNG", ".JPEG", ".TIF", ".WEBP", ".PSB"][..] } else { &["jpg", "tif", "psd"][..] } {
            let error = s
                .execute(
                    if board { "file.export.artboardsToFiles" } else { "file.export.layersToFiles" },
                    json!({"dir":output.path(),"format":format,"iccProfile":true}),
                )
                .unwrap_err();
            assert!(error.to_string().contains("denied batch working profile"), "{error}");
        }
        if board {
            for format in ["bmp", "gif", "pdf", "png8", "png24", "foo.webp", "tga", "../png"] {
                assert!(
                    check_export_working_profile(&s, "file.export.artboardsToFiles", &json!({"format":format,"iccProfile":true})).is_ok(),
                    "{format}: no implicit working ICC read"
                );
            }
        } else {
            assert!(check_export_working_profile(&s, "file.export.layersToFiles", &json!({"format":"png","iccProfile":true})).is_ok());
            let mut writes = 0;
            let error = crate::file_cmds::export_layers_report_with(&s, &json!({"format":"tif","iccProfile":true}), |_, _| {
                writes += 1;
                Ok(())
            })
            .unwrap_err();
            assert!(error.to_string().contains("denied batch working profile"));
            assert_eq!(writes, 0);
        }
        assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
        assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
        assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.past_len(), history);
        assert_eq!(s.active().unwrap().revision, rev);
    }
}

#[test]
fn layers_cmyk_include_profile_preserves_native_formats_and_omits_png_tag() {
    for depth in [SampleType::U8, SampleType::U16] {
        for tagged in [false, true] {
            let mut s = session(ColorMode::Cmyk, depth, false);
            s.execute("edit.colorSettings", json!({"workingCmyk":"gracol-2013-crpc6"})).unwrap();
            if tagged {
                s.execute("edit.assignProfile", json!({"profile":"swop-2013-c3-crpc5"})).unwrap();
            }
            let expected = s.active().unwrap().doc.icc_profile.clone().unwrap_or_else(|| s.color.working(ColorMode::Cmyk).to_bytes());
            s.edit("half-opacity fixture", |doc, _| {
                doc.layers[0].opacity = 0.5;
                Ok(())
            })
            .unwrap();
            let original = s.active().unwrap().doc.clone();
            for format in ["jpg", "tif", "psd", "psb"] {
                let on = export(&mut s, false, format, json!({"iccProfile":true}));
                assert!(profile(&on, format).as_deref() == Some(expected.as_ref()), "ICC mismatch: {depth:?} tagged={tagged} {format}");
                assert_eq!(imagenor_io::import(&format!("out.{format}"), &on).unwrap().document.mode, ColorMode::Cmyk);
                assert!(profile(&export(&mut s, false, format, json!({"iccProfile":false})), format).is_none());
            }
            let on = imagenor_codecs::decode(&export(&mut s, false, "png", json!({"iccProfile":true}))).unwrap();
            let off = imagenor_codecs::decode(&export(&mut s, false, "png", json!({"iccProfile":false}))).unwrap();
            let unset = export(&mut s, false, "png", json!({}));
            assert!(on.icc.is_none());
            assert!(off.icc.is_none());
            assert!(on.layout().is_rgb());
            assert_eq!(on.data(), off.data());
            assert_eq!(on.data(), imagenor_codecs::decode(&unset).unwrap().data());
            assert_eq!(unset, export(&mut s, false, "png", json!({"iccProfile":null})), "null is legacy behavior");
            assert!(Arc::ptr_eq(&original, &s.active().unwrap().doc));
        }
    }
}

#[test]
fn split_cmyk_exact_inks_have_dark_ink_white_paper_and_merge_back() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let mut s = session(ColorMode::Cmyk, depth, false);
        s.edit("ink fixture", |doc, _| {
            let area = doc.bounds();
            let surface = doc.layers[0].surface_mut().unwrap();
            surface.fill_rect(area, &[0.0, 0.0, 0.0, 0.0, 1.0]);
            surface.fill_rect(Rect::new(0, 0, 2, 4), &[1.0, 1.0, 1.0, 0.0, 1.0]);
            surface.fill_rect(Rect::new(2, 0, 4, 4), &[0.2, 0.4, 0.6, 0.8, 1.0]);
            let fmt = PixelFormat { mode: ColorMode::Grayscale, sample: depth, alpha: false };
            for spot in [false, true] {
                let mut sf = Surface::new(fmt);
                sf.fill_rect(area, &[0.25]);
                let mut channel = AlphaChannel::new(if spot { "Ink Tamil தமிழ்" } else { "Alpha" }, sf);
                if spot {
                    channel.spot = Some((Color::rgb(1.0, 0.0, 0.0), 0.5));
                }
                doc.channels.push(channel);
            }
            Ok(())
        })
        .unwrap();
        let source = s.active().unwrap().doc.clone();
        let expected = source.layers[0].surface().unwrap().read_region(source.bounds());
        s.execute("channel.split", json!({})).unwrap();
        assert_eq!(s.documents().len(), 6);
        let tolerance = if depth == SampleType::U8 { 1.0 / 255.0 + 1e-6 } else { 2e-5 };
        for c in 0..4 {
            for x in 0..8 {
                let actual = s.documents()[c].doc.layers[0].surface().unwrap().pixel(x, 0)[0];
                assert!((actual - (1.0 - expected[x as usize * 5 + c])).abs() <= tolerance, "{depth:?} ink{c} x{x}: {actual}");
            }
        }
        for c in 4..6 {
            assert!((s.documents()[c].doc.layers[0].surface().unwrap().pixel(0, 0)[0] - 0.25).abs() <= tolerance, "extra channel polarity stays unchanged");
        }
        s.set_active(0);
        s.execute("channel.merge", json!({"mode":"cmyk","documents":[0,1,2,3]})).unwrap();
        let merged = s.active().unwrap().doc.layers[0].surface().unwrap().read_region(source.bounds());
        for (actual, expected) in merged.iter().zip(&expected) {
            assert!((actual - expected).abs() <= tolerance, "{depth:?}: {actual} vs {expected}");
        }
    }
}

#[test]
fn invalid_icc_flags_leave_floating_source_unchanged_and_write_nothing() {
    for board in [false, true] {
        for tagged in [false, true] {
            let mut s = session(ColorMode::Rgb, SampleType::U8, board);
            if tagged {
                s.execute("edit.assignProfile", json!({"profile":"display-p3"})).unwrap();
            }
            let layer = if board { s.active().unwrap().doc.layers[0].children().unwrap()[0].id } else { s.active().unwrap().doc.layers[0].id };
            s.execute("layer.select", json!({"layer":layer.0})).unwrap();
            s.execute("select.rect", json!({"x":0,"y":0,"width":2,"height":2})).unwrap();
            s.execute("select.float", json!({"dx":2})).unwrap();
            let before = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.past_len();
            let dir = tempfile::tempdir().unwrap();
            for bad in [json!("no"), json!(0), json!([false]), json!({})] {
                let error = s
                    .execute(
                        if board { "file.export.artboardsToFiles" } else { "file.export.layersToFiles" },
                        json!({"dir":dir.path(),"format":"png","iccProfile":bad}),
                    )
                    .unwrap_err();
                assert!(matches!(error, EngineError::BadParams { .. }), "{error}");
                assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
                assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
                assert_eq!(s.active().unwrap().history.past_len(), history);
            }
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }
}

#[test]
fn indexed_layer_exports_honor_icc_in_psd_psb_and_layered_tiff() {
    let mut s = session(ColorMode::Rgb, SampleType::U8, false);
    s.edit("indexed fixture", |doc, _| {
        doc.mode = ColorMode::Indexed;
        doc.color_table = Some(imagenor_doc::ColorTable { colors: vec![[102, 51, 153], [0, 0, 0]], transparent: None });
        doc.icc_profile = Some(Builtin::DisplayP3.profile().to_bytes());
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    for format in ["psd", "psb", "png", "jpg", "tif", "bmp"] {
        assert!(profile(&export(&mut s, false, format, json!({"iccProfile":false})), format).is_none(), "indexed {format}: off");
    }
    for format in ["psd", "psb"] {
        assert!(profile(&export(&mut s, false, format, json!({"iccProfile":true})), format) == before.icc_profile, "indexed {format}: own RGB tag");
    }
    let bytes = export(&mut s, false, "tif", json!({"iccProfile":false,"tiffLayers":true}));
    assert!(imagenor_io::import("out.tif", &bytes).unwrap().document.icc_profile.is_none());
    assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
}

#[test]
fn unsupported_cmyk_stack_retains_rgb_composite_fallback_with_tone_polarity() {
    let mut s = session(ColorMode::Cmyk, SampleType::U8, false);
    s.edit("unsupported blend", |doc, _| {
        doc.layers[0].blend = imagenor_color::blend::BlendMode::Hue;
        Ok(())
    })
    .unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(imagenor_compose::cmyk::render_cmyk(doc, doc.bounds()).is_none());
    let rgb = imagenor_compose::render(doc, doc.bounds());
    let expected: Vec<_> = rgb.px.iter().map(|p| imagenor_raster::from_rgba(&doc.pixel_format(), *p)).collect();
    s.execute("channel.split", json!({})).unwrap();
    for c in 0..4 {
        for (i, p) in expected.iter().enumerate() {
            let actual = s.documents()[c].doc.layers[0].surface().unwrap().pixel((i % 8) as i32, (i / 8) as i32)[0];
            assert!((actual - (1.0 - p[c])).abs() <= 1.0 / 255.0 + 1e-6);
        }
    }
}

#[test]
#[ignore = "manual 24 MP release read-path benchmark"]
fn benchmark_split_cmyk_24mp_read_paths() {
    use std::{hint::black_box, time::Instant};
    let mut doc = Document::with_background("24 MP", Size::new(6000, 4000), ColorMode::Cmyk, SampleType::U8, Color::rgba(0.4, 0.2, 0.6, 1.0));
    doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 3000, 4000), &[1.0, 1.0, 1.0, 0.0, 1.0]);
    let start = Instant::now();
    let rgb = imagenor_compose::render(&doc, doc.bounds());
    let old: Vec<f32> = rgb.px.iter().flat_map(|p| imagenor_raster::from_rgba(&doc.pixel_format(), *p)).collect();
    let old_ms = start.elapsed().as_secs_f64() * 1000.0;
    black_box(&old);
    drop(old);
    drop(rgb);
    let start = Instant::now();
    let ink = imagenor_compose::cmyk::render_cmyk(&doc, doc.bounds()).unwrap();
    let new: Vec<f32> = ink.px.iter().flat_map(|p| p.iter().copied()).collect();
    let new_ms = start.elapsed().as_secs_f64() * 1000.0;
    black_box(&new);
    assert_eq!(&new[..5], &[1.0, 1.0, 1.0, 0.0, 1.0]);
    println!("split_read_24mp,legacy_rgb_ms={old_ms:.2},native_ink_ms={new_ms:.2},samples={}", new.len());
}
