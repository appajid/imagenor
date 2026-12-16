use crate::{ImagenorApp, pen_barrel::BarrelInput, state::Tool};
use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::Harness;
use serde_json::json;
use std::{cell::Cell, rc::Rc};
fn harness() -> (Harness<'static, ImagenorApp>, Rc<Cell<BarrelInput>>) {
    let read = Rc::new(Cell::new(BarrelInput::default()));
    let input = read.clone();
    let mut h = Harness::builder().with_size(vec2(1000., 700.)).with_max_steps(16).build_eframe(move |cc| {
        ImagenorApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = imagenor_engine::Session::new();
        s.execute("file.new", json!({"width":128,"height":128,"background":"transparent"})).unwrap();
        let mut app = ImagenorApp::new(s, Default::default());
        app.ui.tool = Tool::Brush;
        app.services.pen_barrel = Some(Box::new(move || input.take()));
        app
    });
    h.run_steps(4);
    (h, read)
}
fn frame(h: &mut Harness<'static, ImagenorApp>, events: Vec<Event>) {
    let ctx = h.ctx.clone();
    let mut raw = h.input_mut().clone();
    raw.events.extend(events);
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
    *h.input_mut() = raw;
    h.step();
}
fn button(p: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}
fn strokes(h: &Harness<'static, ImagenorApp>) -> usize {
    h.state().session.journal.iter().filter(|(id, _)| id == "paint.stroke").count()
}
#[test]
fn pen_barrel_real_raw_hook_opens_picker_without_paint_and_plain_tip_still_paints() {
    let (mut h, read) = harness();
    let c = h.state().last_canvas_rect.center();
    read.set(BarrelInput { held: true, pressed: true, ..Default::default() });
    frame(&mut h, vec![Event::PointerMoved(c), button(c, true)]);
    read.set(BarrelInput { held: true, ..Default::default() });
    frame(&mut h, vec![button(c, false)]);
    frame(&mut h, vec![]);
    assert!(h.state().ui.brush_picker.is_some());
    assert_eq!(strokes(&h), 0);
    frame(&mut h, vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    frame(&mut h, vec![]);
    assert!(h.state().ui.brush_picker.is_none());
    frame(&mut h, vec![Event::PointerMoved(c), button(c, true)]);
    frame(&mut h, vec![button(c, false)]);
    frame(&mut h, vec![]);
    assert!(strokes(&h) > 0);
    assert!(h.state().ui.brush_picker.is_none());
}
#[test]
fn pen_barrel_real_raw_hook_driver_hover_click_opens_picker_once() {
    let (mut h, read) = harness();
    let c = h.state().last_canvas_rect.center();
    frame(&mut h, vec![Event::PointerMoved(c)]);
    read.set(BarrelInput { pressed: true, clicked: true, tipless: true, ..Default::default() });
    frame(&mut h, vec![]);
    frame(&mut h, vec![]);
    assert!(h.state().ui.brush_picker.is_some());
    assert_eq!(strokes(&h), 0);
}
#[test]
fn pen_barrel_real_raw_hook_focus_loss_releases_secondary_button() {
    let (mut h, read) = harness();
    let c = h.state().last_canvas_rect.center();
    read.set(BarrelInput { held: true, pressed: true, ..Default::default() });
    frame(&mut h, vec![Event::PointerMoved(c), button(c, true)]);
    frame(&mut h, vec![Event::WindowFocused(false)]);
    assert!(!h.ctx.input(|i| i.pointer.button_down(PointerButton::Secondary)));
}
