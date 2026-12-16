//! Off-canvas auto-selection and bounded large-shape marquee probes.
use imagenor_doc::LayerId;
use imagenor_engine::Session;
use serde_json::{Value, json};
fn session(mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":64,"height":64,"mode":mode,"depth":depth,"background":"transparent"})).unwrap();
    s
}
fn pick(s: &mut Session, x: f64, y: f64) -> Value {
    s.execute("layer.pickAt", json!({"x":x,"y":y,"select":false})).unwrap()["layer"].clone()
}
fn marquee(s: &mut Session, x: f64, y: f64) -> Value {
    s.execute("layer.selectInRect", json!({"x":x,"y":y,"width":2,"height":2})).unwrap()["layers"].clone()
}
#[test]
fn raster_pixels_are_pickable_outside_canvas_but_fill_layers_and_context_lists_are_clipped() {
    let mut s = session("rgb", 8);
    s.execute("layer.newFillLayer.solidColor", json!({"color":"#00ff00"})).unwrap();
    s.execute("layer.new.layer", json!({"name":"Outside"})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.edit("paint outside", |doc, _| {
        doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(imagenor_geom::Rect::new(-20, 0, 10, 32), &[1., 0., 0., 1.]);
        Ok(())
    })
    .unwrap();
    assert_eq!(pick(&mut s, -10., 10.), json!(layer.0));
    assert_eq!(pick(&mut s, -10., 50.), Value::Null);
    assert_eq!(marquee(&mut s, -10., 10.), json!([layer.0]));
    assert_eq!(marquee(&mut s, -10., 50.), json!([]));
    assert_eq!(s.execute("layer.pickAt", json!({"x":-10,"y":10,"list":true})).unwrap()["layers"], json!([]));
}
#[test]
fn native_shapes_beyond_canvas_are_picked_at_all_depths_and_modes() {
    for mode in ["rgb", "cmyk"] {
        for depth in [8, 16, 32] {
            let mut s = session(mode, depth);
            let color = if mode == "cmyk" { json!({"mode":"Cmyk","c":[0.95,0.1,0.,0.],"alpha":0.75}) } else { json!("#ff0000c0") };
            let layer = s.execute("shape.create", json!({"kind":"rect","rect":[-20,8,12,12],"fill":color})).unwrap()["layer"].clone();
            assert_eq!(pick(&mut s, -14., 14.), layer);
            assert_eq!(marquee(&mut s, -14., 14.), json!([layer]));
        }
    }
}
#[test]
fn large_transparent_and_hollow_shapes_do_not_steal_off_canvas_marquees() {
    for depth in [8, 16, 32] {
        let mut s = session("cmyk", depth);
        let fill = json!({"mode":"Cmyk","c":[0.95,0.1,0.,0.],"alpha":0.001});
        let layer = s.execute("shape.create", json!({"kind":"rect","rect":[-8232,0,8192,8192],"fill":fill})).unwrap()["layer"].clone();
        let wanted = if depth == 8 { json!([]) } else { json!([layer.clone()]) };
        assert_eq!(marquee(&mut s, -100., 100.), wanted);
        assert_eq!(pick(&mut s, -100., 100.), if depth == 8 { Value::Null } else { layer.clone() });
        s.execute("layer.delete", json!({"layer":layer})).unwrap();
        s.execute("shape.create", json!({"kind":"rect","rect":[-8232,0,8192,8192],"fill":null,"stroke":{"color":"#ff0000","width":2}})).unwrap();
        assert_eq!(marquee(&mut s, -4000., 4000.), json!([]));
    }
}
#[test]
fn artboard_children_remain_clipped_to_the_board() {
    let mut s = session("rgb", 8);
    let board = s.execute("layer.new.artboard", json!({"name":"Board","rect":[0,0,64,64]})).unwrap()["layer"].as_u64().unwrap();
    s.execute("shape.create", json!({"kind":"rect","rect":[-20,8,12,12],"fill":"#ff0000"})).unwrap();
    let child = s.active().unwrap().active_layer.unwrap();
    s.edit("nest", |doc, _| {
        let layer = doc.remove(child).unwrap();
        doc.layer_mut(LayerId(board)).unwrap().children_mut().unwrap().push(layer);
        Ok(())
    })
    .unwrap();
    assert_eq!(pick(&mut s, -14., 14.), Value::Null);
}

#[test]
fn color_under_alpha_that_rounds_to_zero_does_not_make_a_large_probe_visible() {
    for depth in [8, 16, 32] {
        let mut s = session("cmyk", depth);
        let fill = json!({"mode":"Cmyk","c":[0.95,0.1,0.,0.],"alpha":0.0015});
        let layer =
            s.execute("shape.create", json!({"kind":"rect","rect":[-8232,0,8192,8192],"fill":fill,"stroke":{"color":"#000000","width":2}})).unwrap()["layer"]
                .clone();
        // The opaque stroke makes the global alpha bound positive, but it is far from this probe.
        assert_eq!(marquee(&mut s, -4000., 4000.), if depth == 8 { json!([]) } else { json!([layer]) });
    }
}

#[test]
fn a_tall_probe_still_finds_a_wide_feather_without_rendering_the_whole_shape() {
    let mut s = session("rgb", 8);
    let layer = s.execute("shape.create", json!({"kind":"rect","rect":[-8232,0,8192,8192],"fill":"#00ff00"})).unwrap()["layer"].as_u64().unwrap();
    s.edit("feather", |doc, _| {
        let imagenor_doc::LayerContent::Shape(shape) = &mut doc.layer_mut(LayerId(layer)).unwrap().content else { panic!("shape") };
        shape.feather = 700.;
        shape.cache = None;
        Ok(())
    })
    .unwrap();
    assert_eq!(s.execute("layer.selectInRect", json!({"x":-38,"y":0,"width":2,"height":8192})).unwrap()["layers"], json!([layer]));
}
