use imagenor_color::{ColorMode, PixelFormat, SampleType};
use imagenor_geom::Rect;
use imagenor_paint::retouch::{Region, apply_coverage_behind};
use imagenor_raster::Surface;
#[test]
fn clone_behind_native_foreground_shares_opacity_selection_and_source_alpha() {
    let r = Rect::new(0, 0, 1, 1);
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
    let mut target = Surface::with_default(fmt, &[1., 0., 0., 0.5]);
    let source = Region { rect: r, ch: 4, data: vec![0., 0., 1., 0.5] };
    let selection = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false), &[0.25]);
    apply_coverage_behind(&mut target, r, &[1.], 0.5, Some(&selection), false, &source);
    let p = target.read_region(r);
    for (a, b) in p.iter().zip([16. / 17., 0., 1. / 17., 17. / 32.]) {
        assert!((a - b).abs() < 1e-6, "{p:?}");
    }
}
#[test]
fn clone_behind_preserves_signed_hdr_components_and_refuses_opaque_or_locked_targets() {
    let r = Rect::new(0, 0, 1, 1);
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::F32, true);
    let mut target = Surface::with_default(fmt, &[-0.4, 2.0, 0.2, 0.5]);
    let source = Region { rect: r, ch: 4, data: vec![-0.2, 4.0, 0.8, 1.] };
    apply_coverage_behind(&mut target, r, &[1.], 1., None, false, &source);
    assert_eq!(target.read_region(r), vec![-0.3, 3., 0.5, 1.]);
    let before = target.clone();
    assert!(apply_coverage_behind(&mut target, r, &[1.], 1., None, false, &source).is_empty());
    assert_eq!(target, before);
    let mut target = Surface::with_default(fmt, &[0.3, 0.1, 0.2, 0.5]);
    let before = target.clone();
    assert!(apply_coverage_behind(&mut target, r, &[1.], 1., None, true, &source).is_empty());
    assert_eq!(target, before);
    let mut gray = Surface::with_default(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false), &[0.5]);
    let before = gray.clone();
    assert!(apply_coverage_behind(&mut gray, r, &[1.], 1., None, false, &source).is_empty());
    assert_eq!(gray, before);
}
