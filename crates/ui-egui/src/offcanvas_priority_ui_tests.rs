use crate::{
    ImagenorApp, Services,
    canvas::{ToolEvent, tool_event},
    state::Tool,
};
use serde_json::json;
#[test]
fn pasteboard_click_skips_canvas_fill_but_selects_own_pixels_without_moving_them() {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width":64,"height":64,"background":"transparent"})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color":"#00ff00"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("paint outside", |doc, _| {
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(imagenor_geom::Rect::new(-20, 0, 10, 32), &[1., 0., 0., 1.]);
            Ok(())
        })
        .unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    let before = app.session.active().unwrap().doc.clone();
    let history = app.session.active().unwrap().history.past_len();
    let click = |app: &mut ImagenorApp, x, y| {
        tool_event(app, ToolEvent::Down { x, y, pressure: 1. }, egui::Modifiers::NONE);
        tool_event(app, ToolEvent::Up { x, y }, egui::Modifiers::NONE);
    };
    click(&mut app, -10., 50.);
    assert!(app.session.active().unwrap().selected_layers().is_empty());
    click(&mut app, -10., 10.);
    assert_eq!(app.session.active().unwrap().selected_layers(), vec![layer]);
    assert_eq!(*app.session.active().unwrap().doc, *before);
    assert_eq!(app.session.active().unwrap().history.past_len(), history);
}
