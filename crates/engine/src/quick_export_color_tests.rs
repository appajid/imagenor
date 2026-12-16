use super::*;
use imagenor_codecs::{ChannelLayout, Image, SampleType};
use imagenor_doc::Layer;
#[allow(clippy::unwrap_used)] // Fixture failures should fail the test immediately.
fn export_image(session: &mut Session, name: &str, convert_to_srgb: bool) -> Image {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    session.execute("file.export.exportPreferences", json!({"convertToSrgb":convert_to_srgb})).unwrap();
    let active = session.active().unwrap();
    let (revision, history, dirty) = (active.revision, active.history.past_len(), active.is_dirty());
    session.execute("file.export.quickExport", json!({"path":path})).unwrap();
    let active = session.active().unwrap();
    assert_eq!((active.revision, active.history.past_len(), active.is_dirty()), (revision, history, dirty));
    imagenor_codecs::decode(&std::fs::read(path).unwrap()).unwrap()
}
#[test]
fn quick_jpeg_encodes_untagged_rgb32_when_srgb_conversion_is_enabled() {
    for (depth, convert_to_srgb, tagged, expected) in
        [(32, true, false, 96_u8), (32, false, false, 30), (32, true, true, 30), (16, true, false, 30), (8, true, false, 30)]
    {
        let mut session = Session::new();
        session.execute("file.new", json!({"width": 16, "height": 16, "depth": depth, "background": "white"})).unwrap();
        session
            .edit("Paint a neutral midtone", |doc, _| {
                let fmt = doc.pixel_format();
                let bounds = doc.bounds();
                let surface = doc.layers[0].surface_mut().unwrap();
                let gray = 30.0 / 255.0;
                surface.fill_rect(bounds, &imagenor_raster::from_rgba(&fmt, [gray, gray, gray, 1.0]));
                Ok(())
            })
            .unwrap();
        assert!(session.active().unwrap().doc.icc_profile.is_none());
        if tagged {
            session.execute("edit.assignProfile", json!({"profile": "srgb"})).unwrap();
            assert!(session.active().unwrap().doc.icc_profile.is_some());
        }
        session.execute("file.export.exportPreferences", json!({"quickExportFormat": "jpg", "jpegQuality": 100})).unwrap();
        let image = export_image(&mut session, "quick.jpg", convert_to_srgb).convert(ChannelLayout::Rgb, SampleType::U8);
        assert_eq!(image.data().len(), 16 * 16 * 3);
        let center = (8 * 16 + 8) * 3;
        for &channel in &image.data()[center..center + 3] {
            assert!(channel.abs_diff(expected) <= 2, "{depth} bits, convert={convert_to_srgb}, tagged={tagged}: {channel}, expected {expected}");
        }
    }
}

#[test]
fn quick_jpeg_mattes_translucent_rgb32_before_the_srgb_transfer() {
    for (background, convert_to_srgb, expected) in [("transparent", true, 188_u8), ("white", true, 188), ("transparent", false, 128)] {
        let mut session = Session::new();
        session.execute("file.new", json!({"width": 16, "height": 16, "depth": 32, "background": background})).unwrap();
        session
            .edit("Paint half-transparent black", |doc, _| {
                let fmt = doc.pixel_format();
                let mut layer = Layer::raster("Black", fmt);
                layer.surface_mut().unwrap().fill_rect(doc.bounds(), &imagenor_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 0.5]));
                doc.insert_above(None, layer);
                Ok(())
            })
            .unwrap();
        session.execute("file.export.exportPreferences", json!({"quickExportFormat": "jpg", "jpegQuality": 100})).unwrap();
        let image = export_image(&mut session, "quick.jpg", convert_to_srgb).convert(ChannelLayout::Rgb, SampleType::U8);
        let center = (8 * 16 + 8) * 3;
        for &channel in &image.data()[center..center + 3] {
            assert!(channel.abs_diff(expected) <= 2, "{background}, convert={convert_to_srgb}: {channel}, expected {expected}");
        }
    }
}

#[test]
fn quick_png_encodes_untagged_linear_rgb32_and_preserves_alpha() {
    let mut session = Session::new();
    session.execute("file.new", json!({"width":2,"height":2,"depth":32,"background":"transparent"})).unwrap();
    session
        .edit("linear midtone", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(imagenor_geom::Rect::new(0, 0, 2, 2), &[0.5, 0.5, 0.5, 0.5]);
            Ok(())
        })
        .unwrap();
    let image = export_image(&mut session, "quick.png", true).convert(ChannelLayout::Rgba, SampleType::U8);
    assert_eq!(&image.data()[..4], &[188, 188, 188, 128]);
    let image = export_image(&mut session, "quick.png", false).convert(ChannelLayout::Rgba, SampleType::U8);
    assert_eq!(&image.data()[..4], &[128, 128, 128, 128]);
}
