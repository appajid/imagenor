//! Native vector colors through the local picker, preview and command routes.
use crate::{ImagenorApp, Services, color_picker_ui, dialogs, shape_fill_ui, solid_fill_ui, vector_ui};
use imagenor_color::{Color, ColorMode};
use imagenor_doc::{Fill, LayerContent};
use serde_json::json;

fn app(depth: u32) -> ImagenorApp {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width":32,"height":24,"mode":"cmyk","depth":depth,"background":"white"})).unwrap();
    app.run("tools.setColors", json!({"foreground":"#112233","background":"#112233","foregroundCmyk":[0.95,0.1,0.,0.],"backgroundCmyk":[0.,0.,0.,0.9]}))
        .unwrap();
    app
}

#[test]
fn native_cmyk_shape_tool_keeps_fill_and_stroke_separations_at_every_depth() {
    for depth in [8, 16, 32] {
        let mut app = app(depth);
        app.ui.tool_options.shape_fill = true;
        app.ui.tool_options.stroke_width = 2.;
        vector_ui::create_shape(&mut app, json!({"kind":"rect","rect":[4,4,20,16]})).unwrap();
        let st = app.session.active().unwrap();
        let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("shape") };
        assert_eq!(shape.fill, Some(Fill::Solid(Color { mode: ColorMode::Cmyk, c: [0.95, 0.1, 0., 0.], alpha: 1. })));
        assert_eq!(shape.stroke.as_ref().unwrap().paint, Fill::Solid(Color { mode: ColorMode::Cmyk, c: [0., 0., 0., 0.9], alpha: 1. }));
        let surface = shape.cache.as_ref().unwrap();
        let tolerance = if depth == 8 {
            1. / 255.
        } else if depth == 16 {
            1. / 65535.
        } else {
            1e-6
        };
        for (i, want) in [0.95, 0.1, 0., 0.].into_iter().enumerate() {
            assert!((surface.sample_channel(14, 12, i) - want).abs() <= tolerance);
        }
    }
}

#[test]
fn native_cmyk_shape_picker_preserves_noop_and_edits_same_rgb_distinct_inks() {
    let mut app = app(16);
    vector_ui::create_shape(&mut app, json!({"kind":"rect","rect":[4,4,20,16]})).unwrap();
    let revision = app.session.active().unwrap().revision;
    let id = shape_fill_ui::open(&mut app).unwrap();
    let fields = app.ui.dialog_mut(id).unwrap().fields.clone();
    assert_eq!(color_picker_ui::stored_cmyk(&fields), Some([0.95, 0.1, 0., 0.]));
    dialogs::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().revision, revision);
    let id = shape_fill_ui::open(&mut app).unwrap();
    let fields = &mut app.ui.dialog_mut(id).unwrap().fields;
    // Simulate a native-model edit whose display RGB stays unchanged.
    fields.insert("__cmyk".into(), json!([0.8, 0.2, 0.3, 0.4]));
    assert!(!color_picker_ui::color_unchanged(fields));
    assert!(shape_fill_ui::display_doc(&mut app, 0).is_some());
    dialogs::confirm(&mut app, id).unwrap();
    let st = app.session.active().unwrap();
    let LayerContent::Shape(shape) = &st.doc.layer(st.active_layer.unwrap()).unwrap().content else { panic!("shape") };
    assert_eq!(shape.fill, Some(Fill::Solid(Color { mode: ColorMode::Cmyk, c: [0.8, 0.2, 0.3, 0.4], alpha: 1. })));
    assert!(app.session.undo());
}

#[test]
fn native_cmyk_solid_fill_creation_edit_cancel_and_alpha() {
    let mut app = app(16);
    let id = solid_fill_ui::open_new(&mut app).unwrap();
    dialogs::confirm(&mut app, id).unwrap();
    let st = app.session.active().unwrap();
    let layer = st.active_layer.unwrap();
    let LayerContent::Fill(Fill::Solid(color)) = st.doc.layer(layer).unwrap().content else { panic!("fill") };
    assert_eq!(color.mode, ColorMode::Cmyk);
    assert_eq!(color.c, [0.95, 0.1, 0., 0.]);
    app.run(imagenor_engine::solid_fill_cmds::SET, json!({"color":Color{alpha:0.4,..color}})).unwrap();
    let revision = app.session.active().unwrap().revision;
    let id = solid_fill_ui::open(&mut app).unwrap();
    dialogs::confirm(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().revision, revision);
    let id = solid_fill_ui::open(&mut app).unwrap();
    app.ui.dialog_mut(id).unwrap().fields.insert("__cmyk".into(), json!([0.2, 0.3, 0.4, 0.5]));
    let preview = solid_fill_ui::display_doc(&mut app, 0).unwrap().0;
    assert!(matches!(preview.layer(layer).unwrap().content, LayerContent::Fill(Fill::Solid(Color { alpha: 0.4, .. }))));
    dialogs::cancel(&mut app, id).unwrap();
    assert_eq!(app.session.active().unwrap().revision, revision);
    let id = solid_fill_ui::open(&mut app).unwrap();
    app.ui.dialog_mut(id).unwrap().fields.insert("__cmyk".into(), json!([0.2, 0.3, 0.4, 0.5]));
    dialogs::confirm(&mut app, id).unwrap();
    let st = app.session.active().unwrap();
    let LayerContent::Fill(Fill::Solid(actual)) = st.doc.layer(layer).unwrap().content else { panic!("fill") };
    assert_eq!(actual, Color { mode: ColorMode::Cmyk, c: [0.2, 0.3, 0.4, 0.5], alpha: 0.4 });
}
