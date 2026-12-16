use super::*;
use imagenor_color::{ColorMode, SampleType};
use imagenor_doc::{Document, Layer, LayerContent, Size, TextLayer};
use imagenor_geom::Rect;
use imagenor_raster::Surface;

fn photo(mode: ColorMode, depth: SampleType, w: u32, h: u32) -> Document {
    let mut d = Document::new("Budget fixture", Size::new(w, h), mode, depth);
    let fmt = d.pixel_format();
    let mut s = Surface::new(fmt);
    s.fill_rect(Rect::new(0, 0, w as i32, h as i32), &imagenor_raster::from_rgba(&fmt, [0.2, 0.4, 0.6, 1.]));
    d.layers.push(Layer::new("Image", LayerContent::Raster(s)));
    if mode == ColorMode::Rgb {
        d.icc_profile = Some(imagenor_cms::Builtin::DisplayP3.profile().to_bytes());
    }
    d
}
#[test]
fn pixel_budget_psd_preflight_preserves_modes_depths_and_p3_after_admission() {
    for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab, ColorMode::Grayscale] {
        for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
            let d = photo(mode, depth, 16, 16);
            let bytes = export(&d, "source.psd", &Default::default()).unwrap().bytes;
            let small = ImportOptions { psd_max_pixel_bytes: 1, ..Default::default() };
            assert!(matches!(import_with_options("source.psd",&bytes,&small),Err(IoError::PixelBudget{required,limit:1})if required>1));
            let opts = ImportOptions { psd_max_pixel_bytes: 64 << 20, ..Default::default() };
            let back = import_with_options("source.psd", &bytes, &opts).unwrap().document;
            assert_eq!((back.mode, back.depth), (mode, depth));
            assert_eq!(back.icc_profile, d.icc_profile);
            let a = back.layers[0].surface().unwrap().read_region(Rect::new(0, 0, 16, 16));
            let b = d.layers[0].surface().unwrap().read_region(Rect::new(0, 0, 16, 16));
            assert_eq!(a.len(), b.len());
            assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-6), "{mode:?}/{depth:?}");
        }
    }
}
#[test]
fn pixel_budget_skinny_png_and_tiff_are_refused_before_tile_conversion() {
    let d = photo(ColorMode::Rgb, SampleType::U8, 1, 1024);
    for name in ["source.png", "source.tif"] {
        let bytes = export(&d, name, &Default::default()).unwrap().bytes;
        let opts = ImportOptions { flat_max_pixel_bytes: 256 << 10, psd_max_pixel_bytes: 768 << 10, ..Default::default() };
        assert!(matches!(import_with_options(name, &bytes, &opts), Err(IoError::PixelBudget { .. })), "{name}");
        assert_eq!(import(name, &bytes).unwrap().document.size, d.size);
    }
}
#[test]
fn pixel_budget_missing_type_cache_is_admitted_before_rasterisation() {
    let mut d = Document::new("Text", Size::new(120, 80), ColorMode::Rgb, SampleType::U8);
    let t = TextLayer { text: "Imagenor".into(), font_family: "Inter".into(), size_pt: 32., ..Default::default() };
    d.layers.push(Layer::new("Type", LayerContent::Text(t)));
    assert!(matches!(crate::text_import::prepare_with_budget(&mut d, None, 1), Err(IoError::PixelBudget { .. })));
    assert!(matches!(&d.layers[0].content,LayerContent::Text(t)if t.cache.is_none()));
    crate::text_import::prepare_with_budget(&mut d, None, 64 << 20).unwrap();
    assert!(matches!(&d.layers[0].content,LayerContent::Text(t)if t.cache.as_ref().is_some_and(|s|!s.content_bounds().is_empty())));
    assert!(crate::pixel_budget::document_bytes(&d) <= 64 << 20);
}
#[test]
fn pixel_budget_counts_shared_auxiliary_tiles_once() {
    let mut d = photo(ColorMode::Rgb, SampleType::U8, 256, 256);
    let first = crate::pixel_budget::document_bytes(&d);
    assert!(first > 0);
    d.layers.push(d.layers[0].duplicate());
    assert_eq!(crate::pixel_budget::document_bytes(&d), first);
    let fmt = d.pixel_format();
    let mut s = Surface::new(fmt);
    s.fill_rect(Rect::new(0, 0, 256, 256), &imagenor_raster::from_rgba(&fmt, [1., 0., 0., 1.]));
    d.layers.push(Layer::new("Independent", LayerContent::Raster(s)));
    assert_eq!(crate::pixel_budget::document_bytes(&d), first * 2);
    let mut mask = Surface::new(imagenor_color::PixelFormat::GRAY8);
    mask.fill_rect(Rect::new(0, 0, 256, 256), &[0.5]);
    d.selection = Some(mask.clone());
    d.channels.push(imagenor_doc::AlphaChannel::new("Alpha", mask.clone()));
    d.quick_mask = Some(imagenor_doc::AlphaChannel::new("Quick mask", mask));
    assert_eq!(crate::pixel_budget::document_bytes(&d), first * 2 + 256 * 256);
    assert_eq!(crate::pixel_budget::estimate(u32::MAX, u32::MAX, u16::MAX, 32, &[]), u64::MAX);
}
#[test]
fn pixel_budget_preflight_follows_native_dispatch() {
    assert_eq!(import_preflight("x.png", b"\x89PNG\r\n\x1a\n"), ImportPreflight::Flat);
    assert_eq!(import_preflight("x.psd", b"8BPS\0\0"), ImportPreflight::Psd);
    assert_eq!(import_preflight("x.tif", b"II*\0"), ImportPreflight::Tiff);
    assert_eq!(import_preflight("x.svg", b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), ImportPreflight::Unbounded);
    assert_eq!(import_preflight("x.ignr", b"PCF1"), ImportPreflight::Unbounded);
}
