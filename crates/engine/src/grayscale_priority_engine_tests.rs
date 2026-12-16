use super::*;
fn layered(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":12,"height":8,"depth":depth,"background":"white"})).unwrap();
    s.execute("layer.new.layer", json!({"name":"Translucent color"})).unwrap();
    s.execute("edit.fill", json!({"color":"#ff8800","opacity":50})).unwrap();
    s.execute("layer.newAdjustmentLayer.vibrance", json!({"vibrance":25})).unwrap();
    s
}
#[test]
fn grayscale_flatten_matches_explicit_flatten_and_conversion_with_one_undo() {
    for depth in [8, 16, 32] {
        let mut s = layered(depth);
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        let mut reference = layered(depth);
        reference.execute("layer.flattenImage", json!({})).unwrap();
        reference.execute("image.mode.grayscale", json!({})).unwrap();
        s.execute("image.mode.grayscale", json!({"flatten":true})).unwrap();
        let state = s.active().unwrap();
        assert_eq!(state.doc.layers.len(), 1);
        assert_eq!(state.doc.mode, ColorMode::Grayscale);
        assert_eq!(state.history.past_len(), history + 1);
        assert_eq!(imagenor_compose::flatten(&state.doc).px, imagenor_compose::flatten(&reference.active().unwrap().doc).px);
        assert!(s.undo());
        assert_eq!(*s.active().unwrap().doc, *before);
    }
}
#[test]
fn invalid_grayscale_flatten_is_atomic_and_default_keeps_layers() {
    let mut s = layered(8);
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    for value in [json!("yes"), json!(1), json!([]), Value::Null] {
        assert!(s.execute("image.mode.grayscale", json!({"flatten":value})).is_err());
        assert_eq!(*s.active().unwrap().doc, *before);
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.layers.len(), before.layers.len());
}
#[test]
fn grayscale_flatten_rejects_unrenderable_sparse_canvas_before_mutation() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":40000,"height":40000,"background":"transparent"})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    assert!(s.execute("image.mode.grayscale", json!({"flatten":true})).is_err());
    assert_eq!(*s.active().unwrap().doc, *before);
    assert_eq!(s.active().unwrap().history.past_len(), history);
}
