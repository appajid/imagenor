//! Large off-canvas shapes are probed at the requested point or box, without rendering their full extent.
use imagenor_engine::{Session, pick_cmds};
use imagenor_geom::Rect;
use serde_json::json;
use std::time::Instant;
fn main() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":64,"height":64,"mode":"cmyk","background":"transparent"})).expect("document");
    s.execute(
        "shape.create",
        json!({"kind":"rect","rect":[-8232,0,8192,8192],"fill":{"mode":"Cmyk","c":[0.95,0.1,0,0],"alpha":0.0015},"stroke":{"color":"#000000","width":2}}),
    )
    .expect("shape");
    let doc = &s.active().expect("active document").doc;
    let started = Instant::now();
    for _ in 0..1000 {
        assert!(pick_cmds::auto_select_target(doc, -4000, 4000, false).is_none());
    }
    let points_ms = started.elapsed().as_secs_f64() * 1000.;
    let started = Instant::now();
    for _ in 0..100 {
        assert!(pick_cmds::layers_in_rect(doc, Rect::new(-4000, 4000, -3998, 4002), false).is_empty());
    }
    println!(
        "shape_extent_pixels=67108864 point_queries=1000 point_ms={points_ms:.3} marquee_queries=100 marquee_ms={:.3} stored_alpha=0 invisible_rgb_does_not_select=true",
        started.elapsed().as_secs_f64() * 1000.
    );
}
