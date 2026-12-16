use super::*;
use imagenor_doc::LayerId;

fn fixture() -> (ImagenorApp, LayerId, LayerId) {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100})).unwrap();
    let mut shape =
        |color| LayerId(app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 60, 60], "fill": color})).unwrap()["layer"].as_u64().unwrap());
    let bottom = shape("#ff0000");
    let top = shape("#0000ff");
    app.ui.tool = Tool::PathSelection;
    (app, bottom, top)
}

#[test]
fn active_layers_pick_through_an_unselected_shape_and_keep_the_selected_set() {
    let (mut app, bottom, top) = fixture();
    app.run("layer.select", json!({"layer": bottom.0})).unwrap();
    app.ui.tool_options.path_select_all_layers = false;
    assert_eq!(path_selection_pick(&app, [40.0, 40.0], 2.0), Some(bottom));
    app.ui.tool_options.path_select_all_layers = true;
    assert_eq!(path_selection_pick(&app, [40.0, 40.0], 2.0), Some(top));
    app.run("layer.select", json!({"layer": top.0, "mode": "add"})).unwrap();
    app.ui.tool_options.path_select_all_layers = false;
    select_picked_layer(&mut app, bottom);
    let st = app.session.active().unwrap();
    assert_eq!(st.active_layer, Some(bottom));
    assert_eq!(st.selected_layers().len(), 2);
    assert!(st.selected_layers().contains(&top));
    assert_eq!(pick_shape_at(&st.doc, [40.0, 40.0], 2.0), Some(top), "Direct Selection's unfiltered picking remains independent");
}

#[test]
fn empty_click_only_deselects_in_all_layers_without_shift() {
    for (all, shift, keep) in [(false, false, true), (true, true, true), (true, false, false)] {
        let (mut app, _, top) = fixture();
        app.ui.tool_options.path_select_all_layers = all;
        path_selection_finish_with_shift(&mut app, [180.0, 90.0], [180.0, 90.0], shift);
        assert_eq!(app.session.active().unwrap().selected_layers().contains(&top), keep, "all {all}, shift {shift}");
    }
}

#[test]
fn reset_tool_keeps_select_mode_and_reset_all_restores_all_layers() {
    let (mut app, _, _) = fixture();
    app.ui.tool_options.path_select_all_layers = false;
    crate::tool_reset::invoke(&mut app, "tool.reset", &json!({})).unwrap().unwrap();
    assert!(!app.ui.tool_options.path_select_all_layers);
    crate::tool_reset::invoke(&mut app, "tool.resetAll", &json!({"confirmed": true})).unwrap().unwrap();
    assert!(app.ui.tool_options.path_select_all_layers);
    let mut saved = serde_json::to_value(crate::state::ToolOptions::default()).unwrap();
    saved.as_object_mut().unwrap().remove("path_select_all_layers");
    let old: crate::state::ToolOptions = serde_json::from_value(saved).unwrap();
    assert!(old.path_select_all_layers, "older preferences keep today's All Layers behavior");
}

#[test]
fn control_select_mode_is_validated_before_any_field_changes() {
    use crate::control::{ControlRequest, Outcome, handle};
    let (mut app, _, _) = fixture();
    let ctx = egui::Context::default();
    let (req, _) = ControlRequest::new("ui.set", json!({"tool": "brush", "pathSelectLayers": "typo"}));
    let Outcome::Done(reply) = handle(&mut app, &ctx, &req) else { panic!("immediate validation") };
    assert_eq!(reply["ok"], false);
    assert_eq!(app.ui.tool, Tool::PathSelection);
    let (req, _) = ControlRequest::new("ui.set", json!({"pathSelectLayers": "active"}));
    let Outcome::Done(reply) = handle(&mut app, &ctx, &req) else { panic!("immediate setting") };
    assert_eq!(reply["ok"], true);
    assert!(!app.ui.tool_options.path_select_all_layers);
}
