use super::*;
use serde_json::json;
#[test]
fn smoothing_live_commit_and_replay_agree_for_pen_mouse_modes_and_depths() {
    for mode in ["rgb", "cmyk", "lab", "gray"] {
        for depth in [8, 16, 32] {
            for pen in [false, true] {
                let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
                let file = json!({"width":100,"height":80,"background":"transparent","mode":mode,"depth":depth});
                let brush = json!({"brush":{"size":5,"hardness":1.0,"smoothing":{"enabled":true,"amount":0.25,"catchUpOnEnd":true}}});
                app.run("file.new", file.clone()).unwrap();
                app.run("tools.setBrush", brush.clone()).unwrap();
                if pen {
                    app.stylus.feed.set(Some(crate::stylus::PenSample::default()));
                }
                app.ui.tool = Tool::Brush;
                app.stylus.clock_ms = 0.;
                tool_event(&mut app, ToolEvent::Down { x: 10., y: 40., pressure: 1. }, egui::Modifiers::NONE);
                for (i, (x, y)) in [(30., 10.), (50., 40.), (70., 10.), (90., 40.)].into_iter().enumerate() {
                    app.stylus.clock_ms = (i + 1) as f64 * 8.;
                    tool_event(&mut app, ToolEvent::Move { x, y, pressure: 1. }, egui::Modifiers::NONE);
                }
                tool_event(&mut app, ToolEvent::Up { x: 90., y: 40. }, egui::Modifiers::NONE);
                let (_, p) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.stroke").unwrap();
                assert!(p["points"].as_array().unwrap().iter().all(|p| p[8].as_f64() == Some(if pen { 1. } else { 0. })), "{mode}/{depth}/{pen}");
                let mut replay = imagenor_engine::Session::new();
                replay.execute("file.new", file).unwrap();
                replay.execute("tools.setBrush", brush).unwrap();
                replay.execute("paint.stroke", p.clone()).unwrap();
                let rect = imagenor_geom::Rect::new(0, 0, 100, 80);
                assert_eq!(
                    app.session.active().unwrap().doc.layers[0].surface().unwrap().read_region(rect),
                    replay.active().unwrap().doc.layers[0].surface().unwrap().read_region(rect),
                    "{mode}/{depth}/{pen}"
                );
            }
        }
    }
}
#[test]
fn smoothing_shift_click_reaches_the_click_without_end_catchup() {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":120,"height":120,"background":"transparent"})).unwrap();
    app.run("tools.setBrush", json!({"brush":{"size":5,"hardness":1.0,"smoothing":{"enabled":true,"amount":0.8,"catchUpOnEnd":false}}})).unwrap();
    app.ui.tool = Tool::Brush;
    tool_event(&mut app, ToolEvent::Down { x: 10., y: 10., pressure: 1. }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 10., y: 10. }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Down { x: 100., y: 100., pressure: 1. }, egui::Modifiers::SHIFT);
    tool_event(&mut app, ToolEvent::Up { x: 100., y: 100. }, egui::Modifiers::SHIFT);
    let (_, p) = app.session.journal.iter().rev().find(|(id, _)| id == "paint.stroke").unwrap();
    assert_eq!(p["smoothing"], false);
    assert!(app.session.active().unwrap().doc.layers[0].surface().unwrap().rgba(100, 100)[3] > 0.9);
    assert_eq!(app.session.tools.brush.smoothing.amount, 0.8);
}

#[test]
fn smoothing_leash_is_a_transient_guide_hidden_by_extras() {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":100,"height":80})).unwrap();
    app.run("tools.setBrush", json!({"brush":{"smoothing":{"enabled":true,"amount":0.8}}})).unwrap();
    app.ui.tool = Tool::Brush;
    tool_event(&mut app, ToolEvent::Down { x: 10., y: 40., pressure: 1. }, egui::Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 90., y: 40., pressure: 1. }, egui::Modifiers::NONE);
    let xf = ViewXform {
        rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200., 100.)),
        zoom: 1.,
        center: [50., 40.],
        flip: false,
        rotation: 0.,
        aspect: 1.,
    };
    for visible in [true, false, true] {
        app.ui.view.extras = visible;
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput { screen_rect: Some(xf.rect), ..Default::default() });
        draw_smoothing_feedback(&app, &ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("leash"))), &xf);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        assert_eq!(out.shapes.len(), if visible { 3 } else { 0 });
    }
}
