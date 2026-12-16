use super::*;
#[test]
fn smoothing_input_identity_and_old_point_formats_are_preserved() {
    let p = serde_json::json!({"points":[[1,2],[1,2,1],[1,2,1,0,0,0,16,1,0],[1,2,1,0,0,0,16,1,1],{"x":1,"y":2,"pressure":1},{"x":1,"y":2,"pressure":1,"pressurePresent":false}]});
    let pts = parse_points(&p, "paint.stroke").unwrap();
    assert_eq!(pts.iter().map(|p| p.pressure_present).collect::<Vec<_>>(), [false, true, false, true, true, false]);
    assert!(pts.iter().all(|p| p.pressure == 1.0));
    let old: StrokePoint = serde_json::from_str(r#"{"x":1,"y":2}"#).unwrap();
    assert!(!old.pressure_present);
}
#[test]
fn tools_without_smoothing_keep_zigzag_corners_at_all_native_depths() {
    let paint = |cmd: &str, enabled: bool, depth: u32| {
        let mut s = Session::new();
        s.execute("file.new", serde_json::json!({"width":100,"height":50,"depth":depth,"background":"#33993f"})).unwrap();
        s.execute("tools.setBrush", serde_json::json!({"brush":{"smoothing":{"enabled":enabled,"amount":0.0}}})).unwrap();
        s.execute(cmd, serde_json::json!({"points":[[10,40],[30,10],[50,40],[70,10],[90,40]],"size":4,"hardness":1.0,"spacing":0.1,"color":"#ff0000"}))
            .unwrap();
        s.active().unwrap().doc.layers[0].surface().unwrap().read_region(imagenor_geom::Rect::new(0, 0, 100, 50))
    };
    for depth in [8, 16, 32] {
        for cmd in ["paint.colorReplacement", "paint.backgroundEraser"] {
            assert_eq!(paint(cmd, true, depth), paint(cmd, false, depth), "{cmd}/{depth}");
        }
        assert_ne!(paint("paint.stroke", true, depth), paint("paint.stroke", false, depth), "Brush corners/{depth}");
    }
}
