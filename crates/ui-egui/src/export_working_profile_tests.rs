#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Export As (#17199): Document Profile describes untagged pixels in the session working space.

use super::replay;
use crate::{ImagenorApp, Services};
use imagenor_cms::{Builtin, Intent};
use imagenor_doc::{Color, ColorMode, Document, SampleType, Size};
use serde_json::json;
use std::{cell::RefCell, rc::Rc, sync::Arc};

type Writes = Rc<RefCell<Vec<Vec<u8>>>>;

fn app(mode: ColorMode, tagged: Option<Builtin>) -> (Box<ImagenorApp>, Writes) {
    let writes = Writes::default();
    let captured = writes.clone();
    let services = Services {
        export: Some(Box::new(|doc, path, settings| {
            imagenor_io::export(doc, path, &settings.io_options()).map(|result| (result.bytes, result.warnings)).map_err(|error| error.to_string())
        })),
        write: Some(Box::new(move |_, bytes| {
            captured.borrow_mut().push(bytes.to_vec());
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), services);
    app.session
        .execute(
            "edit.colorSettings",
            json!({"workingRgb": Builtin::ProPhotoCompat.id(), "workingGray": Builtin::GrayGamma22.id(), "policyRgb": "off", "policyGray": "off"}),
        )
        .unwrap();
    let (left, right) = match mode {
        ColorMode::Grayscale => ([0.25, 0.25, 0.25, 1.0], [0.65, 0.65, 0.65, 1.0]),
        _ => ([200.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0], [30.0 / 255.0, 60.0 / 255.0, 200.0 / 255.0, 1.0]),
    };
    let mut doc = Document::with_background("working-profile", Size::new(8, 4), mode, SampleType::U8, Color::rgba(left[0], left[1], left[2], left[3]));
    let surface = doc.layers[0].surface_mut().unwrap();
    surface.fill_rect(imagenor_geom::Rect::from_xywh(4, 0, 4, 4), &imagenor_raster::from_rgba(&surface.format(), right));
    doc.icc_profile = tagged.map(|profile| profile.profile().to_bytes());
    // Add the exact fixture without an import-policy conversion or mismatch prompt.
    app.session.add_document(doc, None);
    (Box::new(app), writes)
}

fn pixels(doc: &Document) -> Vec<[f32; 4]> {
    let surface = doc.layers[0].surface().unwrap();
    (0..doc.size.height).flat_map(|y| (0..doc.size.width).map(move |x| surface.rgba(x as i32, y as i32))).collect()
}

fn replay_png(app: &mut ImagenorApp, writes: &Writes, profile: &str, embed: bool) -> (Document, Option<Arc<Vec<u8>>>) {
    replay(app, &json!({"path": "out.png", "format": "png", "profile": profile, "embedProfile": embed, "transparency": true, "metadata": "none"})).unwrap();
    let bytes = writes.borrow_mut().pop().expect("replay writes the encoded PNG");
    let icc = encoded_png_icc(&bytes).map(Arc::new);
    let decoded = imagenor_codecs::decode(&bytes).unwrap();
    assert_eq!(decoded.icc.as_deref(), icc.as_ref().map(|profile| profile.as_slice()), "full PNG decoder must retain the actual iCCP profile");
    (imagenor_io::import("out.png", &bytes).unwrap().document, icc)
}

#[test]
fn document_profile_png_embeds_working_or_tagged_rgb_and_gray_without_changing_pixels() {
    for (mode, working, own) in [(ColorMode::Rgb, Builtin::ProPhotoCompat, Builtin::DisplayP3), (ColorMode::Grayscale, Builtin::GrayGamma22, Builtin::SGray)] {
        for tagged in [None, Some(own)] {
            let (mut app, writes) = app(mode, tagged);
            let source = app.session.active().unwrap().doc.clone();
            let before = (*source).clone();
            assert_eq!(source.icc_profile, tagged.map(|profile| profile.profile().to_bytes()), "the fixture keeps its original tag state");
            let samples = pixels(&source);
            let expected_icc = tagged.unwrap_or(working).profile().to_bytes();
            for embed in [true, false] {
                let (output, encoded_icc) = replay_png(&mut app, &writes, "document", embed);
                assert_eq!(output.size, source.size);
                assert_eq!(output.mode, mode);
                assert_eq!(encoded_icc.as_ref().map(|icc| icc.as_slice()), embed.then_some(expected_icc.as_slice()), "{mode:?} {tagged:?} embed={embed}");
                assert_eq!(pixels(&output), samples, "Document Profile must tag without converting the samples");
                assert!(Arc::ptr_eq(&source, &app.session.active().unwrap().doc), "export must retain the source document");
                assert_eq!(pixels(&source), samples, "the source samples stay unchanged");
                assert_eq!(*source, before, "export must not change the source ICC or pixels");
            }
        }
    }
}

#[test]
fn explicit_srgb_png_converts_from_working_rgb_and_gray_and_keeps_embedding_optional() {
    for (mode, working) in [(ColorMode::Rgb, Builtin::ProPhotoCompat), (ColorMode::Grayscale, Builtin::GrayGamma22)] {
        let (mut app, writes) = app(mode, None);
        let source = app.session.active().unwrap().doc.clone();
        let before = (*source).clone();
        assert!(source.icc_profile.is_none(), "the conversion source is actually untagged");
        let original_pixels = pixels(&source);
        let mut expected = before.clone();
        expected.icc_profile = Some(working.profile().to_bytes());
        imagenor_engine::color_cmds::convert_document(&mut expected, Builtin::Srgb.profile(), Intent::Perceptual, true).unwrap();
        let samples = pixels(&expected);
        assert_ne!(samples, original_pixels, "the fixture must distinguish conversion from working-profile tagging");
        let srgb = Builtin::Srgb.profile().to_bytes();
        for embed in [true, false] {
            let (output, encoded_icc) = replay_png(&mut app, &writes, "srgb", embed);
            assert_eq!(output.size, source.size);
            assert_eq!(output.mode, ColorMode::Rgb);
            assert_eq!(encoded_icc.as_ref().map(|icc| icc.as_slice()), embed.then_some(srgb.as_slice()), "{mode:?} embed={embed}");
            assert_eq!(pixels(&output), samples, "explicit sRGB must keep its pixel conversion, not just change the tag");
            assert!(Arc::ptr_eq(&source, &app.session.active().unwrap().doc));
            assert_eq!(pixels(&source), original_pixels, "the source samples stay unchanged");
            assert_eq!(*source, before, "export must not change the source ICC or pixels");
        }
    }
}

#[test]
fn preview_source_cache_tracks_working_profile_without_editing_the_document() {
    let (mut app, _) = app(ColorMode::Rgb, None);
    let source = app.session.active().unwrap().doc.clone();
    let ctx = egui::Context::default();
    let first = super::preview_working_source(&app, &ctx, source.clone()).unwrap();
    assert!(Arc::ptr_eq(&first, &super::preview_working_source(&app, &ctx, source.clone()).unwrap()));
    assert_eq!(first.icc_profile, Some(Builtin::ProPhotoCompat.profile().to_bytes()));
    app.session.execute("edit.colorSettings", json!({"workingRgb":"display-p3"})).unwrap();
    let next = super::preview_working_source(&app, &ctx, source.clone()).unwrap();
    assert!(!Arc::ptr_eq(&first, &next));
    assert_eq!(next.icc_profile, Some(Builtin::DisplayP3.profile().to_bytes()));
    assert!(source.icc_profile.is_none());
    assert!(Arc::ptr_eq(&source, &app.session.active().unwrap().doc));
}

#[test]
fn pending_layer_export_keeps_the_captured_working_profile() {
    let (mut app, writes) = app(ColorMode::Rgb, None);
    app.services.file_dialog = Some(Box::new(|_, _, reply| reply.send(Some(crate::FileDialogAnswer::SaveTo("out.png".into())))));
    let id = app.session.active().unwrap().doc.layers[0].id;
    let fields = json!({"format":"png","profile":"document","embedProfile":true,"metadata":"none","transparency":true}).as_object().unwrap().clone();
    super::confirm_layers(&mut app, &fields, &[id]).unwrap();
    app.session.execute("edit.colorSettings", json!({"workingRgb":"display-p3"})).unwrap();
    app.poll_file_dialog(&egui::Context::default(), None);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let bytes = writes.borrow_mut().pop().unwrap();
    assert_eq!(encoded_png_icc(&bytes).as_deref(), Some(Builtin::ProPhotoCompat.profile().to_bytes().as_slice()));
}

// Independent zlib oracle, checked against the complete PNG decoder in replay_png.
fn encoded_png_icc(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let mut at = 8;
    while let Some(head) = bytes.get(at..at + 8) {
        let len = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        let data = &bytes[at + 8..at + 8 + len];
        if &head[4..8] == b"iCCP" {
            let offset = data.iter().position(|b| *b == 0).unwrap() + 1;
            assert_eq!(data[offset], 0);
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(&data[offset + 1..]).take(1 << 20).read_to_end(&mut out).unwrap();
            assert_eq!(out.len(), u32::from_be_bytes(out[..4].try_into().unwrap()) as usize);
            return Some(out);
        }
        at += 12 + len;
    }
    None
}

#[test]
fn denied_working_profile_read_blocks_export_and_a_previously_cached_preview() {
    let (mut app, writes) = app(ColorMode::Rgb, None);
    let source = app.session.active().unwrap().doc.clone();
    let ctx = egui::Context::default();
    super::preview_working_source(&app, &ctx, source.clone()).unwrap();
    app.session.authorize =
        Some(|id, _| if id == "edit.profileInfo" { Err(imagenor_engine::EngineError::Other("denied export working profile".into())) } else { Ok(()) });
    assert!(super::preview_working_source(&app, &ctx, source.clone()).unwrap_err().contains("denied export working profile"));
    let error = replay(&mut app, &json!({"path":"out.png","format":"png","profile":"document","embedProfile":true})).unwrap_err();
    assert!(error.contains("denied export working profile"));
    assert!(writes.borrow().is_empty());
    assert!(source.icc_profile.is_none());
    assert!(Arc::ptr_eq(&source, &app.session.active().unwrap().doc));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn layers_to_files_dialog_defaults_to_the_working_profile_and_exports_it() {
    let (mut app, _) = app(ColorMode::Rgb, None);
    let source = app.session.active().unwrap().doc.clone();
    let dir = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    let opened = crate::menus::invoke(&mut app, &ctx, "file.export.layersToFiles", json!({})).unwrap();
    let id = opened["dialog"].as_u64().unwrap();
    let fields = &mut app.ui.dialog_mut(id).unwrap().fields;
    assert_eq!(fields["iccProfile"], json!(true));
    assert_eq!(fields["__labels"]["iccProfile"], "Include ICC Profile");
    fields.insert("dir".into(), json!(dir.path().to_string_lossy()));
    let result = crate::dialogs::confirm(&mut app, id).unwrap();
    let bytes = std::fs::read(result["files"][0].as_str().unwrap()).unwrap();
    assert_eq!(encoded_png_icc(&bytes).as_deref(), Some(Builtin::ProPhotoCompat.profile().to_bytes().as_slice()));
    assert!(source.icc_profile.is_none());
    assert!(Arc::ptr_eq(&source, &app.session.active().unwrap().doc));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn artboards_to_files_dialog_defaults_to_working_icc_and_honors_unchecked() {
    for (mode, working) in [(ColorMode::Rgb, Builtin::ProPhotoCompat), (ColorMode::Grayscale, Builtin::GrayGamma22)] {
        let (mut app, _) = app(mode, None);
        app.session.execute("layer.new.artboardFromLayers", json!({"name":"Profile Board"})).unwrap();
        let source = app.session.active().unwrap().doc.clone();
        let dir = tempfile::tempdir().unwrap();
        let ctx = egui::Context::default();
        for embed in [true, false] {
            let opened = crate::menus::invoke(&mut app, &ctx, "file.export.artboardsToFiles", json!({})).unwrap();
            let id = opened["dialog"].as_u64().unwrap();
            let fields = &mut app.ui.dialog_mut(id).unwrap().fields;
            assert_eq!(fields["iccProfile"], json!(true));
            assert_eq!(fields["__labels"]["iccProfile"], "Include ICC Profile");
            fields.insert("dir".into(), json!(dir.path()));
            fields.insert("iccProfile".into(), json!(embed));
            let result = crate::dialogs::confirm(&mut app, id).unwrap();
            let bytes = std::fs::read(result["files"][0].as_str().unwrap()).unwrap();
            let decoded = imagenor_codecs::decode(&bytes).unwrap();
            assert_eq!(decoded.icc.as_deref(), embed.then(|| working.profile().to_bytes()).as_ref().map(|p| p.as_slice()));
            assert_eq!(decoded.icc, encoded_png_icc(&bytes));
            assert!(source.icc_profile.is_none());
            assert!(Arc::ptr_eq(&source, &app.session.active().unwrap().doc));
        }
    }
}
