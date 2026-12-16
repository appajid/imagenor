use imagenor_automation::Headless;
use serde_json::json;
#[test]
fn inline_vector_paths_convert_to_shapes_without_filesystem_authority() {
    let mut app = Headless::new();
    app.command_run("file.new", json!({"width":32,"height":32})).unwrap();
    let reply = app.command_run("path.toShape", json!({"path":{"subpaths":[{"knots":[[2,2],[24,2],[24,24]],"closed":true}]},"fill":"#1278ab"})).unwrap();
    assert!(reply["layer"].as_u64().is_some(), "{reply}");
    assert!(app.command_run("path.toShape", json!({"path":"/synthetic-not-a-host-path"})).is_err());
}
