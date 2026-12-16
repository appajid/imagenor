//! #12602: the Clone Stamp's Behind mode (`"mode": "behind"`). The source goes beneath the
//! layer's pixels: it shows where the layer is transparent and leaves existing pixels alone, with native channel compositing. The live stroke shows what the commit paints, and
//! every other mode paints what it painted before.

use imagenor_paint::StrokePoint;
use serde_json::json;

use imagenor_engine::{Session, retouch_cmds::LiveRetouch};
use serde_json::Value;

const W: i32 = 64;
const H: i32 = 48;
const RED: [f32; 4] = [0.8, 0.1, 0.1, 1.0];
const RED_HALF: [f32; 4] = [0.8, 0.1, 0.1, 0.5];
const BLUE: [f32; 4] = [0.1, 0.2, 0.9, 1.0];

/// A 64 x 48 document at `depth` with a new layer above the Background whose pixels are `f`.
fn session(depth: u64, f: impl Fn(i32, i32) -> [f32; 4]) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth, "mode": "rgb"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let data: Vec<f32> =
            (b.y0..b.y1).flat_map(|y| (b.x0..b.x1).map(move |x| (x, y))).flat_map(|(x, y)| imagenor_raster::from_rgba(&fmt, f(x, y))).collect();
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

/// Opaque red on the left half, transparent on the right.
fn half(x: i32, _: i32) -> [f32; 4] {
    if x < W / 2 { RED } else { [0.0; 4] }
}

/// Blue source on the left, opaque red next, half-transparent red on the right.
fn mixed(x: i32, _: i32) -> [f32; 4] {
    if x < 32 {
        BLUE
    } else if x < 48 {
        RED
    } else {
        RED_HALF
    }
}

/// A fully opaque layer.
fn opaque(_: i32, _: i32) -> [f32; 4] {
    RED
}

/// The active layer's pixels, row by row.
fn pixels(doc: &imagenor_doc::Document, s: &Session) -> Vec<[f32; 4]> {
    let surf = doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap();
    (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)).collect()
}

/// The active layer's pixels in the session's document.
fn layer(s: &Session) -> Vec<[f32; 4]> {
    pixels(&s.active().unwrap().doc, s)
}

/// The pixel at (x, y) of a row-by-row list.
fn at(px: &[[f32; 4]], x: i32, y: i32) -> [f32; 4] {
    px[(y * W + x) as usize]
}

/// History steps taken so far.
fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

/// A hard click that samples blue from the left half, with `extra` on top.
fn stroke(extra: Value) -> Value {
    let mut p = json!({
        "points": [[48, 24]], "size": 16, "hardness": 100,
        "source": [16, 24], "sampleLayer": "current", "aligned": true
    });
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

/// Runs [`stroke`] as `paint.cloneStamp`.
fn clone(s: &mut Session, extra: Value) -> Value {
    s.execute("paint.cloneStamp", stroke(extra)).unwrap()
}

/// A half-filled layer: the filled half is untouched and the transparent half gets the source.
#[test]
fn clone_behind_behind_paints_only_where_the_layer_is_transparent() {
    for depth in [8, 16, 32] {
        let mut s = session(depth, half);
        let before = layer(&s);
        let n = steps(&s);
        clone(&mut s, json!({"mode": "behind"}));
        assert_eq!(steps(&s), n + 1, "one History step");
        let got = layer(&s);
        let source = at(&before, 20, 24);
        for y in 0..H {
            for x in 0..W {
                let (g, tag) = (at(&got, x, y), format!("{depth}-bit ({x}, {y})"));
                if x < W / 2 {
                    assert_eq!(g, at(&before, x, y), "{tag}: an existing pixel changed");
                } else if (44..52).contains(&x) && (20..28).contains(&y) {
                    assert_eq!(g, source, "{tag}: the transparent half was painted");
                } else if !(36..60).contains(&x) || !(10..38).contains(&y) {
                    assert_eq!(g, [0.0; 4], "{tag}: outside the stroke");
                }
            }
        }
        assert!(s.undo());
        assert_eq!(layer(&s), before);
    }
}

/// Opaque pixels keep their colour; half-transparent pixels keep their share above the source.
#[test]
fn clone_behind_behind_goes_beneath_partly_transparent_pixels() {
    for depth in [8, 16, 32] {
        let mut s = session(depth, mixed);
        let before = layer(&s);
        clone(&mut s, json!({"mode": "behind"}));
        let behind = layer(&s);
        let mut normal = session(depth, mixed);
        clone(&mut normal, json!({"mode": "normal"}));
        let normal = layer(&normal);
        let tag = format!("{depth}-bit");
        let blue = at(&before, 28, 24);
        assert_eq!(at(&behind, 28, 24), blue, "{tag}: outside the stroke");
        assert_eq!(at(&behind, 44, 24), at(&before, 44, 24), "{tag}: an opaque pixel changed");
        assert_eq!(at(&normal, 44, 24), blue, "{tag}: Normal paints over the pixel");
        let got = at(&behind, 52, 24);
        assert!((got[3] - 1.0).abs() < 1e-4, "{tag}: {got:?}");
        for c in 0..3 {
            assert!((got[c] - (0.5 * RED[c] + 0.5 * BLUE[c])).abs() < 0.02, "{tag}: {got:?} over {BLUE:?}");
        }
        assert_eq!(at(&normal, 52, 24), at(&normal, 44, 24), "{tag}: Normal replaces the pixel");
    }
}

/// Opacity weighs what goes onto transparency; existing pixels still do not move.
#[test]
fn clone_behind_behind_follows_opacity_on_transparency() {
    let mut s = session(32, half);
    clone(&mut s, json!({"mode": "behind", "opacity": 50}));
    let px = layer(&s);
    assert!((at(&px, 44, 24)[3] - 0.5).abs() < 1e-3, "{:?}", at(&px, 44, 24));
    assert_eq!(at(&px, 20, 24), RED);
}

/// Opaque pixels, locked transparency and the Background take nothing, live or committed.
#[test]
fn clone_behind_behind_paints_nothing_without_transparency_to_paint_into() {
    let mut s = session(8, opaque);
    let before = layer(&s);
    clone(&mut s, json!({"mode": "behind"}));
    assert_eq!(layer(&s), before, "opaque pixels");
    let live = LiveRetouch::begin(&s, "paint.cloneStamp", &stroke(json!({"mode": "behind"}))).unwrap().doc.clone();
    assert_eq!(pixels(&live, &s), before, "the live stroke too");

    let mut s = session(8, half);
    s.edit("lock", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().locks.transparency = true;
        Ok(())
    })
    .unwrap();
    let before = layer(&s);
    clone(&mut s, json!({"mode": "behind"}));
    assert_eq!(layer(&s), before, "locked transparency");
    let live = LiveRetouch::begin(&s, "paint.cloneStamp", &stroke(json!({"mode": "behind"}))).unwrap().doc.clone();
    assert_eq!(pixels(&live, &s), before, "the live stroke too");

    let mut s = Session::new();
    s.execute("file.new", json!({"width": W, "height": H})).unwrap();
    let before = layer(&s);
    clone(&mut s, json!({"mode": "behind"}));
    assert_eq!(layer(&s), before, "the Background");
}

/// The live stroke, fed point by point, shows what the commit paints.
#[test]
fn clone_behind_the_live_behind_stroke_matches_the_commit() {
    let all = [[40.0, 24.0], [50.0, 20.0], [56.0, 28.0]];
    let pts = |v: &[[f64; 2]]| v.iter().map(|q| StrokePoint::new(q[0], q[1], 1.0)).collect::<Vec<_>>();
    for depth in [8, 16] {
        let mut s = session(depth, half);
        let before = layer(&s);
        let opts = |v: &[[f64; 2]]| {
            json!({
                "points": v, "size": 14, "hardness": 40, "opacity": 70,
                "source": [8, 24], "sampleLayer": "current", "aligned": true, "mode": "behind"
            })
        };
        let shown = {
            let mut live = LiveRetouch::begin(&s, "paint.cloneStamp", &opts(&all[..1])).unwrap();
            live.push(&pts(&all[1..2])).unwrap();
            live.push(&pts(&all[2..])).unwrap();
            live.doc.clone()
        };
        clone(
            &mut s,
            json!({
                "points": all, "size": 14, "hardness": 40, "opacity": 70,
                "source": [8, 24], "sampleLayer": "current", "aligned": true, "mode": "behind"
            }),
        );
        let tag = format!("{depth}-bit");
        let committed = layer(&s);
        assert_eq!(pixels(&shown, &s), committed, "{tag}");
        assert_ne!(committed, before, "{tag}: the stroke painted");
        assert!((0..H).all(|y| (0..W / 2).all(|x| at(&committed, x, y) == at(&before, x, y))), "{tag}: opaque pixels kept");
    }
}

/// Without `"mode": "behind"` the stroke is the blend-mode stroke it was: over the pixels.
#[test]
fn clone_behind_other_modes_still_paint_over_the_pixels() {
    let run = |extra: Value| {
        let mut s = session(8, mixed);
        clone(&mut s, extra);
        layer(&s)
    };
    let (plain, normal, multiply, behind) = (run(json!({})), run(json!({"mode": "normal"})), run(json!({"mode": "multiply"})), run(json!({"mode": "behind"})));
    assert_eq!(plain, normal, "Normal is the default");
    let kept = at(&behind, 44, 24);
    assert!((0..3).all(|c| (kept[c] - RED[c]).abs() < 0.02), "behind keeps the opaque pixel: {kept:?}");
    let over = at(&normal, 44, 24);
    assert!((0..3).all(|c| (over[c] - BLUE[c]).abs() < 0.02), "Normal replaces it: {over:?}");
    assert_ne!(at(&multiply, 44, 24), at(&normal, 44, 24));
    let mut s = session(8, mixed);
    let (before, n) = (layer(&s), steps(&s));
    assert!(s.execute("paint.cloneStamp", stroke(json!({"mode": "beneath"}))).is_err());
    assert_eq!((layer(&s), steps(&s)), (before, n));
}

/// Inside a selection only: the selection weighs Behind as it weighs the other modes.
#[test]
fn clone_behind_behind_respects_the_selection() {
    let mut s = session(8, mixed);
    s.execute("select.rect", json!({"x": 48, "y": 0, "width": 16, "height": H})).unwrap();
    let before = layer(&s);
    clone(&mut s, json!({"mode": "behind"}));
    let px = layer(&s);
    assert_eq!(at(&px, 44, 24), at(&before, 44, 24), "outside the selection");
    assert_ne!(at(&px, 52, 24), at(&before, 52, 24), "inside the selection");
}
#[test]
fn clone_behind_keeps_native_cmyk_separations_and_live_wrap_matches_commit_at_all_depths() {
    for depth in [8, 16, 32] {
        for wrap in [false, true] {
            let mut s = Session::new();
            s.execute("file.new", json!({"width":64,"height":48,"mode":"cmyk","depth":depth,"background":"transparent"})).unwrap();
            s.edit("native fixture", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                for y in 0..48 {
                    for x in 0..64 {
                        surf.write_pixel(x, y, if x < 32 { &[0.8, 0.2, 0.1, 0.05, 1.0] } else { &[0.0, 0.0, 0.0, 1.0, 0.5] });
                    }
                }
                Ok(())
            })
            .unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            let before = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone();
            let options = |points: Value| json!({"points":points,"size":16,"hardness":100,"source":[16,24],"mode":"behind","wrap":wrap});
            let mut live = LiveRetouch::begin(&s, "paint.cloneStamp", &options(json!([[60, 24]]))).unwrap();
            live.push(&[StrokePoint::new(68., 24., 1.)]).unwrap();
            let shown = live.doc.layer(id).unwrap().surface().unwrap().clone();
            s.execute("paint.cloneStamp", options(json!([[60, 24], [68, 24]]))).unwrap();
            let got = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
            assert_eq!(&shown, got);
            let eps = if depth == 8 { 0.008 } else { 0.00004 };
            let at = got.read_region(imagenor_geom::Rect::new(60, 24, 61, 25));
            assert!((at[0] - 0.4).abs() < eps, "{depth} wrap={wrap}: {at:?}");
            assert!((at[3] - 0.525).abs() < eps);
            assert!((at[4] - 1.).abs() < eps);
            assert_eq!(
                got.read_region(imagenor_geom::Rect::new(4, 24, 5, 25)),
                before.read_region(imagenor_geom::Rect::new(4, 24, 5, 25)),
                "opaque wrapped destination preserves native source ink"
            );
            assert!(s.undo());
            assert_eq!(s.active().unwrap().doc.layer(id).unwrap().surface().unwrap(), &before);
        }
    }
}
