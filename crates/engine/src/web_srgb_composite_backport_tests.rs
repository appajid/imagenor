//! Relative ICC oracles for upstream #14312, using original synthetic layer samples.
use super::*;
use imagenor_cms::{Builtin, Intent};
use imagenor_color::{BlendMode, ColorMode, SampleType};
use imagenor_doc::{Fill, Layer, Size};
use imagenor_raster::Surface;

fn fixture() -> Document {
    let mut d = Document::new("Wide gamut", Size::new(8, 4), ColorMode::Rgb, SampleType::U8);
    d.icc_profile = Some(Builtin::AdobeRgbCompat.profile().to_bytes());
    let mut base = Surface::new(d.pixel_format());
    base.fill_rect(Rect::new(0, 0, 6, 4), &[0.8, 0.1, 0.2, 1.0]);
    d.layers.push(Layer::new("Base", LayerContent::Raster(base)));
    let mut top = Surface::new(d.pixel_format());
    top.fill_rect(Rect::new(1, 0, 7, 4), &[0.1, 0.7, 0.1, 1.0]);
    let mut layer = Layer::new("Translucent", LayerContent::Raster(top));
    layer.opacity = 0.5;
    d.layers.push(layer);
    d
}
fn rgba(d: &Document) -> Vec<u8> {
    imagenor_compose::flatten(d).to_rgba8().pixels
}
fn converted_composite(doc: &Document) -> Document {
    let mut d = doc.clone();
    let surface = crate::file_cmds::flattened_checked(doc, doc.pixel_format(), "test").unwrap();
    d.layers = vec![Layer::new("Composite", LayerContent::Raster(surface))];
    crate::color_cmds::convert_document(&mut d, Builtin::Srgb.profile(), Intent::Perceptual, true).unwrap();
    d
}

#[test]
fn source_space_composite_is_converted_before_quick_and_web_export() {
    let d = fixture();
    let before = d.clone();
    let expected = rgba(&converted_composite(&d));
    let mut old = d.clone();
    crate::color_cmds::convert_document(&mut old, Builtin::Srgb.profile(), Intent::Perceptual, true).unwrap();
    assert_ne!(expected, rgba(&old), "fixture distinguishes blending order");
    let (web, _, _) = web_document(&d, &json!({}), &WebSettings::default()).unwrap();
    assert_eq!(rgba(&web), expected);
    assert_eq!(d, before, "export preparation preserves source layers and profile");
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::new();
    s.add_document(d, None);
    s.execute("file.export.exportPreferences", json!({"quickExportFormat":"png","convertToSrgb":true})).unwrap();
    for command in ["file.export.quickExport", "file.export.saveForWebLegacy"] {
        let path = dir.path().join(format!("{command}.png"));
        s.execute(command, json!({"path":path,"format":"png24","convertToSrgb":true})).unwrap();
        let decoded = imagenor_codecs::decode(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(decoded.to_rgba8().to_vec(), expected, "{command}");
    }
}

#[test]
fn composite_conversion_keeps_partial_and_empty_alpha() {
    let d = fixture();
    let before = rgba(&d);
    let (out, _, _) = web_document(&d, &json!({}), &WebSettings::default()).unwrap();
    let after = rgba(&out);
    assert_eq!(before.as_chunks::<4>().0.iter().map(|p| p[3]).collect::<Vec<_>>(), after.as_chunks::<4>().0.iter().map(|p| p[3]).collect::<Vec<_>>());
    assert!(after.as_chunks::<4>().0.iter().any(|p| p[3] == 0));
    assert!(after.as_chunks::<4>().0.iter().any(|p| p[3] > 0 && p[3] < 255));
    assert!(out.background().is_none(), "export flatten is an unlocked normal layer");
}

#[test]
fn conversion_off_keeps_samples_and_original_size_rounding_uses_composite() {
    let d = fixture();
    let off = WebSettings { convert_to_srgb: false, ..Default::default() };
    let (out, _, _) = web_document(&d, &json!({}), &off).unwrap();
    assert_eq!(out.layers, d.layers);
    assert_eq!(rgba(&out), rgba(&d));
    let (rounded, _, _) = web_document(&d, &json!({"percent":100.1}), &WebSettings::default()).unwrap();
    assert_eq!(rgba(&rounded), rgba(&converted_composite(&d)));
}

#[test]
fn resized_exports_keep_the_existing_per_layer_order() {
    let d = fixture();
    let mut expected = Session::new();
    expected.add_document(d.clone(), None);
    expected.execute("edit.convertToProfile", json!({"profile":"srgb","intent":"perceptual"})).unwrap();
    expected.execute("image.imageSize", json!({"width":4,"height":2,"resample":"bicubic"})).unwrap();
    let (out, x, y) = web_document(&d, &json!({"width":4,"height":2}), &WebSettings::default()).unwrap();
    assert_eq!((x, y), (0.5, 0.5));
    assert_eq!(rgba(&out), rgba(&expected.active().unwrap().doc));
}

#[test]
fn unsupported_profiles_depths_and_layer_features_keep_the_old_path() {
    let d = fixture();
    assert!(flattens_before_srgb(&d));
    for depth in [SampleType::U16, SampleType::F32] {
        let mut other = d.clone();
        other.depth = depth;
        assert!(!flattens_before_srgb(&other));
    }
    let mut other = d.clone();
    other.icc_profile = Some(Builtin::DisplayP3.profile().to_bytes());
    assert!(!flattens_before_srgb(&other));
    let mut other = d.clone();
    other.layers[1].blend = BlendMode::Multiply;
    assert!(!flattens_before_srgb(&other));
    let mut other = d.clone();
    other.layers[1].excluded_channels = 1;
    assert!(!flattens_before_srgb(&other));
    let mut other = d.clone();
    other.layers[1].content = LayerContent::Fill(Fill::Solid(imagenor_color::Color::WHITE));
    assert!(!flattens_before_srgb(&other));
    other.layers[1].visible = false;
    assert!(flattens_before_srgb(&other), "hidden content does not render");
    let mut grouped = d.clone();
    grouped.layers = vec![Layer::group("Group", grouped.layers)];
    assert!(flattens_before_srgb(&grouped));
}
