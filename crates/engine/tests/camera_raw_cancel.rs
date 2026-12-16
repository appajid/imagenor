use imagenor_algo::camera_raw::CameraRaw;
use imagenor_color::{ColorMode, PixelFormat, SampleType};
use imagenor_engine::lens_cmds::camera_raw_surface_until;
use imagenor_geom::Rect;
use imagenor_raster::Surface;
use std::cell::Cell;
#[test]
fn camera_raw_cancel_never_modifies_source_or_returns_partial_surface_at_any_depth() {
    for depth in SampleType::ALL {
        let mut surface = Surface::with_default(PixelFormat::new(ColorMode::Rgb, depth, true), &[0.25, 0.4, 0.6, 0.4]);
        surface.write_pixel(8, 6, &[0.3, 0.5, 0.7, 0.4]);
        let before = surface.clone();
        let area = Rect::new(0, 0, 16, 12);
        let params = CameraRaw { exposure: 1., highlights: -20., ..Default::default() };
        assert!(camera_raw_surface_until(&surface, area, &params, &|| true).is_none());
        assert_eq!(surface, before);
        let polls = Cell::new(0);
        let stop = || {
            polls.set(polls.get() + 1);
            polls.get() >= 5
        };
        assert!(camera_raw_surface_until(&surface, area, &params, &stop).is_none());
        assert_eq!(surface, before);
        let polls = Cell::new(0);
        let complete = || {
            polls.set(polls.get() + 1);
            false
        };
        let output = camera_raw_surface_until(&surface, area, &params, &complete).unwrap();
        let total = polls.get();
        assert!(total > 5);
        assert_eq!(output.sample_channel(8, 6, 3), surface.sample_channel(8, 6, 3));
        let polls = Cell::new(0);
        let late = || {
            polls.set(polls.get() + 1);
            polls.get() >= total
        };
        assert!(camera_raw_surface_until(&surface, area, &params, &late).is_none());
        assert_eq!(surface, before);
    }
}
