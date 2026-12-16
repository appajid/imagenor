//! #16533: original ink patches and the public non-separable CMYK rule; no external image oracle.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
use imagenor_color::blend::blend_rgb;
use imagenor_color::convert::with_cmyk_space;
use imagenor_color::{Color, ColorMode, PixelFormat, SampleType};
use imagenor_doc::{Document, Size};
use std::sync::Arc;

fn fixture(mode: ColorMode, depth: SampleType, profile: Option<&str>) -> Session {
    let mut doc = Document::with_background("Replacement inks", Size::new(32, 16), mode, depth, Color::rgba(0.4, 0.3, 0.6, 0.7));
    doc.layers[0].locks = Default::default();
    if mode == ColorMode::Cmyk {
        let bounds = doc.bounds();
        doc.layers[0].surface_mut().unwrap().fill_rect(bounds, &[0.12, 0.62, 0.8, 0.17, 0.7]);
    }
    let mut s = Session::new();
    s.add_document(doc, None);
    if let Some(profile) = profile {
        s.execute("edit.assignProfile", json!({"profile":profile})).unwrap();
    }
    s.execute("tools.setColors", json!({"foreground":[0.03,0.2,0.9,1.0]})).unwrap();
    s
}
fn pixel(s: &Session, x: i32) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, 8)
}
fn params(mode: &str) -> Value {
    json!({"points":[[8,8]],"size":8,"hardness":100,"mode":mode,"tolerance":100,"antiAlias":false})
}
fn ink_rule(base: &[f32], fg: [f32; 4]) -> Vec<f32> {
    let b = blend_rgb(imagenor_color::BlendMode::Color, [1.0 - base[0], 1.0 - base[1], 1.0 - base[2]], [1.0 - fg[0], 1.0 - fg[1], 1.0 - fg[2]]);
    vec![1.0 - b[0], 1.0 - b[1], 1.0 - b[2], base[3], base[4]]
}
fn near(actual: &[f32], expected: &[f32], depth: SampleType) {
    let eps = if depth == SampleType::U8 { 0.51 / 255.0 } else { 2.0 / 65535.0 };
    assert_eq!(actual.len(), expected.len());
    for (a, b) in actual.iter().zip(expected) {
        assert!((a - b).abs() <= eps, "{depth:?}: {actual:?} vs {expected:?}");
    }
}
#[test]
fn picked_inks_keep_backdrop_black_alpha_and_complemented_cmy_luminance() {
    for profile in [None, Some("gracol-2013-crpc6")] {
        let mut s = fixture(ColorMode::Cmyk, SampleType::U8, profile);
        let chosen = [0.3, 0.1, 0.8, 0.4];
        s.execute("tools.setColors", json!({"foreground":[0.03,0.2,0.9,1.0],"foregroundCmyk":chosen})).unwrap();
        let before = pixel(&s, 8);
        let outside = pixel(&s, 26);
        let want = ink_rule(&before, chosen);
        s.execute("paint.colorReplacement", params("color")).unwrap();
        let after = pixel(&s, 8);
        near(&after, &want, SampleType::U8);
        assert_eq!(after[3..], before[3..]);
        assert_eq!(pixel(&s, 26), outside);
        let lum = |p: &[f32]| imagenor_color::blend::lum([1.0 - p[0], 1.0 - p[1], 1.0 - p[2]]);
        assert!((lum(&before) - lum(&after)).abs() < 0.005);
    }
}
#[test]
fn foreground_rgb_is_converted_through_the_document_profile() {
    let mut s = fixture(ColorMode::Cmyk, SampleType::U8, Some("gracol-2013-crpc6"));
    let before = pixel(&s, 8);
    let space = doc_cmyk_space(&s);
    assert!(space.is_some());
    let fg = with_cmyk_space(space.as_ref(), || imagenor_color::convert::rgb_to_cmyk([0.03, 0.2, 0.9]));
    let want = ink_rule(&before, fg);
    let wrong = ink_rule(&before, with_cmyk_space(None, || imagenor_color::convert::rgb_to_cmyk([0.03, 0.2, 0.9])));
    assert!(want.iter().zip(&wrong).any(|(a, b)| (a - b).abs() > 0.02), "fixture distinguishes profiles");
    s.execute("paint.colorReplacement", params("color")).unwrap();
    near(&pixel(&s, 8), &want, SampleType::U8);
}
#[test]
fn tolerance_matching_reads_the_documents_own_cmyk_space() {
    let mut s = fixture(ColorMode::Cmyk, SampleType::U8, Some("gracol-2013-crpc6"));
    let space = doc_cmyk_space(&s);
    let before = pixel(&s, 8);
    let fmt = s.active().unwrap().doc.pixel_format();
    let own = with_cmyk_space(space.as_ref(), || imagenor_raster::to_rgba(&fmt, &before));
    let default = with_cmyk_space(None, || imagenor_raster::to_rgba(&fmt, &before));
    assert!((0..3).any(|i| (own[i] - default[i]).abs() > 0.03));
    s.execute("tools.setColors", json!({"background":[own[0],own[1],own[2],1.0]})).unwrap();
    let mut p = params("color");
    p["sampling"] = json!("backgroundSwatch");
    p["tolerance"] = json!(1);
    s.execute("paint.colorReplacement", p).unwrap();
    assert_ne!(pixel(&s, 8), before, "matching in the correct profile must actually paint");
}
#[test]
fn live_dabs_reenter_own_profile_and_match_commit_undo_redo() {
    for depth in [SampleType::U8, SampleType::U16] {
        let mut s = fixture(ColorMode::Cmyk, depth, Some("gracol-2013-crpc6"));
        let before = s.active().unwrap().doc.clone();
        let id = s.active().unwrap().active_layer.unwrap();
        let mut live = live_color_replacement(&s, &params("color")).unwrap();
        let other = fixture(ColorMode::Cmyk, depth, Some("swop-2013-c3-crpc5"));
        let ambient = doc_cmyk_space(&other);
        with_cmyk_space(ambient.as_ref(), || {
            live.push(&[StrokePoint::new(12.0, 8.0, 1.0)]).unwrap();
            assert!(Arc::ptr_eq(&imagenor_color::convert::active_cmyk_space().unwrap(), ambient.as_ref().unwrap()), "effect restores surrounding thread scope");
        });
        assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
        let shown = live.doc.clone();
        let mut p = params("color");
        p["points"] = json!([[8, 8], [12, 8]]);
        s.execute("paint.colorReplacement", p).unwrap();
        for x in [8, 12, 26] {
            near(&pixel(&s, x), &shown.layer(id).unwrap().surface().unwrap().pixel(x, 8), depth);
        }
        assert_eq!(s.active().unwrap().doc.icc_profile, before.icc_profile);
        let after = (*s.active().unwrap().doc).clone();
        assert!(s.undo());
        assert_eq!(*s.active().unwrap().doc, *before);
        assert!(s.redo());
        assert_eq!(*s.active().unwrap().doc, after);
    }
}
#[test]
fn unmeasured_depths_modes_and_rgb_keep_the_rgb_blend_rule() {
    use imagenor_color::BlendMode;
    for (model, depth) in [
        (ColorMode::Rgb, SampleType::U8),
        (ColorMode::Rgb, SampleType::U16),
        (ColorMode::Rgb, SampleType::F32),
        (ColorMode::Cmyk, SampleType::U8),
        (ColorMode::Cmyk, SampleType::U16),
        (ColorMode::Cmyk, SampleType::F32),
    ] {
        for (name, mode) in [("hue", BlendMode::Hue), ("saturation", BlendMode::Saturation), ("color", BlendMode::Color), ("luminosity", BlendMode::Luminosity)]
        {
            if model == ColorMode::Cmyk && depth == SampleType::U8 && name == "color" {
                continue;
            }
            let mut s = fixture(model, depth, (model == ColorMode::Cmyk).then_some("gracol-2013-crpc6"));
            let before = pixel(&s, 8);
            let fmt: PixelFormat = s.active().unwrap().doc.pixel_format();
            let scope = doc_cmyk_space(&s);
            let expected = with_cmyk_space(scope.as_ref(), || {
                let rgb = imagenor_raster::to_rgba(&fmt, &before);
                let out = blend_rgb(mode, [rgb[0], rgb[1], rgb[2]], [0.03, 0.2, 0.9]);
                imagenor_raster::from_rgba(&fmt, [out[0], out[1], out[2], rgb[3]])
            });
            s.execute("paint.colorReplacement", params(name)).unwrap();
            near(&pixel(&s, 8), &expected, depth);
        }
    }
}
#[test]
fn zero_flow_and_selection_protect_untouched_inks() {
    let mut s = fixture(ColorMode::Cmyk, SampleType::U8, Some("gracol-2013-crpc6"));
    let before = pixel(&s, 8);
    let mut p = params("color");
    p["flow"] = json!(0);
    s.execute("paint.colorReplacement", p).unwrap();
    assert_eq!(pixel(&s, 8), before);
    s.execute("select.rect", json!({"x":24,"y":0,"width":8,"height":16})).unwrap();
    s.execute("paint.colorReplacement", params("color")).unwrap();
    assert_eq!(pixel(&s, 8), before);
}
