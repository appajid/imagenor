use super::*;
use imagenor_color::{Color, ColorMode};
use imagenor_doc::text::{CharStyle, FontFeature, FontVariation, Kerning};
fn fixture(text: &str) -> (ImagenorApp, u64, egui::Context) {
    let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":64,"height":48})).unwrap();
    let id = app.run("type.create", json!({"text":text,"size":12})).unwrap()["layer"].as_u64().unwrap();
    edit(&mut app, id, 0, text.chars().count());
    (app, id, egui::Context::default())
}
fn edit(app: &mut ImagenorApp, id: u64, a: usize, b: usize) {
    app.ui.text_edit = Some(TextEdit {
        layer: id,
        document: None,
        caret: b,
        anchor: a,
        session: format!("styled-{id}"),
        created: false,
        mask: false,
        dragging: false,
        resize: None,
        preedit: None,
    });
}
fn layer(app: &ImagenorApp, id: u64) -> TextLayer {
    text_layer(&app.session.active().unwrap().doc, LayerId(id)).unwrap().clone()
}
fn style(color: Color) -> CharStyle {
    CharStyle {
        color,
        language: Some("hi-IN".into()),
        tracking: 37.,
        baseline_shift_pt: 2.,
        size_pt: 17.,
        weight: 700,
        italic: true,
        underline: true,
        strikethrough: true,
        faux_bold: true,
        faux_italic: true,
        kerning: Kerning::Optical,
        kern: 3.,
        features: vec![FontFeature { tag: "ss01".into(), value: 1 }],
        variations: vec![FontVariation { axis: "wght".into(), value: 650. }],
        ..Default::default()
    }
}
#[test]
fn styled_clipboard_unicode_selection_keeps_native_color_and_every_resolved_attribute() {
    let (mut app, id, ctx) = fixture("aक़🌿நz");
    let mut first = style(Color { mode: ColorMode::Cmyk, c: [0.8, 0.2, 0.1, 0.05], alpha: 0.6 });
    first.style_sheet = Some(77);
    let second = CharStyle { color: Color::rgb(0.1, 0.2, 0.3), language: Some("ta-IN".into()), ..Default::default() };
    app.run("type.edit", json!({"layer":id,"runs":[{"start":1,"end":3,"characterStyle":first},{"start":3,"end":5,"characterStyle":second}]})).unwrap();
    edit(&mut app, id, 1, 5);
    assert_eq!(copy_selection(&mut app, &ctx), Some([1, 5]));
    let clip = app.ui.styled_text_clipboard.clone().unwrap();
    assert_eq!(clip.text, "क़🌿ந");
    assert_eq!(clip.runs.iter().map(|r| r.0).collect::<Vec<_>>(), vec![2, 2]);
    let dest = app.run("type.create", json!({"text":"XY","size":30})).unwrap()["layer"].as_u64().unwrap();
    edit(&mut app, dest, 1, 1);
    paste(&mut app, "क़🌿ந");
    let out = layer(&app, dest);
    assert_eq!(out.text, "Xक़🌿நY");
    let runs = out.char_runs();
    assert_eq!(runs[1].style, clip.runs[0].1);
    assert_eq!(runs[2].style, clip.runs[1].1);
    assert_eq!(runs[1].style.color.mode, ColorMode::Cmyk);
    assert_eq!(runs[1].style.color.c, [0.8, 0.2, 0.1, 0.05]);
    assert_eq!(runs[1].style.style_sheet, None);
}
#[test]
fn styled_clipboard_cut_paste_and_undo_are_atomic() {
    let (mut app, id, ctx) = fixture("Hello दुनिया");
    app.run("type.edit", json!({"layer":id,"runs":[{"start":6,"end":12,"characterStyle":style(Color::rgb(0.1,0.2,0.3))}]})).unwrap();
    let before = layer(&app, id);
    edit(&mut app, id, 6, 12);
    cut_selection(&mut app, &ctx);
    assert_eq!(layer(&app, id).text, "Hello ");
    paste(&mut app, "दुनिया");
    assert_eq!(layer(&app, id).char_runs(), before.char_runs());
    app.run("edit.undo", json!({})).unwrap();
    assert_eq!(layer(&app, id).text, before.text);
    assert_eq!(layer(&app, id).char_runs(), before.char_runs());
}
#[test]
fn styled_clipboard_unmatched_external_text_and_typing_inherit_destination() {
    let (mut app, id, ctx) = fixture("R");
    app.run("type.edit", json!({"layer":id,"runs":[{"start":0,"end":1,"characterStyle":style(Color::rgb(1.,0.,0.))}]})).unwrap();
    copy_selection(&mut app, &ctx).unwrap();
    let dest = app.run("type.create", json!({"text":"B","size":24,"color":"#0000ff"})).unwrap()["layer"].as_u64().unwrap();
    edit(&mut app, dest, 1, 1);
    let blue = layer(&app, dest).char_runs()[0].style.clone();
    paste(&mut app, "External");
    insert_typed(&mut app, "R");
    let out = layer(&app, dest);
    assert_eq!(out.text, "BExternalR");
    assert!(out.char_runs().iter().all(|r| r.style == blue));
}
#[test]
fn styled_clipboard_plain_runs_clear_destination_features_variations_and_language() {
    let (mut app, id, ctx) = fixture("Plain");
    let plain = layer(&app, id).char_runs()[0].style.clone();
    copy_selection(&mut app, &ctx).unwrap();
    let dest = app.run("type.create", json!({"text":"Z"})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.edit", json!({"layer":dest,"runs":[{"start":0,"end":1,"characterStyle":style(Color::rgb(1.,0.,0.))}]})).unwrap();
    edit(&mut app, dest, 1, 1);
    paste(&mut app, "Plain");
    let runs = layer(&app, dest).char_runs();
    assert_eq!(runs.last().unwrap().style, plain);
}
#[test]
fn styled_clipboard_crlf_paste_matches_normalized_copy() {
    let (mut app, id, ctx) = fixture("A\nक");
    app.run("type.edit", json!({"layer":id,"runs":[{"start":0,"end":3,"characterStyle":style(Color::rgb(1.,0.,0.))}]})).unwrap();
    copy_selection(&mut app, &ctx).unwrap();
    let dest = app.run("type.create", json!({"text":""})).unwrap()["layer"].as_u64().unwrap();
    edit(&mut app, dest, 0, 0);
    paste(&mut app, "A\r\nक");
    let out = layer(&app, dest);
    assert_eq!(out.text, "A\nक");
    assert_eq!(out.char_runs()[0].style, layer(&app, id).char_runs()[0].style);
}
#[test]
fn styled_clipboard_invalid_imported_metric_inherits_caret_run_without_losing_other_styles() {
    let (mut app, id, _) = fixture("DX");
    app.run("type.edit", json!({"layer":id,"runs":[{"start":1,"end":2,"size":31,"tracking":99}]})).unwrap();
    let fallback = layer(&app, id).char_runs()[1].style.clone();
    let mut imported = style(Color::rgb(1., 0., 0.));
    imported.size_pt = 1e30;
    imported.tracking = 1e30;
    app.ui.styled_text_clipboard = Some(crate::state::StyledTextClipboard { text: "I".into(), runs: vec![(1, imported.clone())] });
    edit(&mut app, id, 2, 2);
    paste(&mut app, "I");
    let out = layer(&app, id);
    assert_eq!(out.text, "DXI");
    let pasted = &out.char_runs()[2].style;
    assert_eq!(pasted.size_pt, fallback.size_pt);
    assert_eq!(pasted.tracking, fallback.tracking);
    assert_eq!(pasted.color, imported.color);
    assert_eq!(pasted.language, imported.language);
}
#[test]
fn styled_clipboard_invalid_native_run_rejects_replacement_before_any_mutation() {
    let (mut app, id, _) = fixture("Original");
    let before = app.session.active().unwrap().doc.clone();
    for bad in [json!({"size_pt":1e30}), json!({"weight":0}), json!({"color":{"mode":"Rgb","c":[1e100,0,0,0],"alpha":1}})] {
        let mut run = serde_json::to_value(CharStyle::default()).unwrap();
        for (k, v) in bad.as_object().unwrap() {
            run[k] = v.clone();
        }
        assert!(
            app.run("type.edit", json!({"layer":id,"replace":{"start":0,"end":8,"text":"Changed"},"runs":[{"start":0,"end":7,"characterStyle":run}]})).is_err()
        );
        assert_eq!(*app.session.active().unwrap().doc, *before);
    }
}
#[test]
fn styled_clipboard_transient_state_is_not_saved_in_ui_preferences() {
    let (mut app, _, ctx) = fixture("Private clipboard");
    copy_selection(&mut app, &ctx).unwrap();
    let encoded = serde_json::to_value(&app.ui).unwrap();
    assert!(encoded.get("styled_text_clipboard").is_none());
    let restored: crate::state::UiState = serde_json::from_value(encoded).unwrap();
    assert!(restored.styled_text_clipboard.is_none());
}
#[test]
fn styled_clipboard_real_menu_copy_cut_and_bare_paste_use_text_selection() {
    let (mut app, id, ctx) = fixture("Menu दुनिया");
    edit(&mut app, id, 5, 11);
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let ctx = ui.ctx();
        crate::menus::invoke(&mut app, ctx, "edit.copy", json!({})).unwrap();
    });
    output.textures_delta.clear();
    assert!(output.platform_output.commands.iter().any(|c| matches!(c,egui::OutputCommand::CopyText(s) if s=="दुनिया")));
    assert_eq!(app.ui.styled_text_clipboard.as_ref().unwrap().text, "दुनिया");
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let ctx = ui.ctx();
        crate::menus::invoke(&mut app, ctx, "edit.cut", json!({})).unwrap();
        crate::menus::invoke(&mut app, ctx, "edit.paste", json!({})).unwrap();
    });
    output.textures_delta.clear();
    assert_eq!(layer(&app, id).text, "Menu ");
    assert!(output.viewport_output.values().any(|o| o.commands.iter().any(|c| matches!(c, egui::ViewportCommand::RequestPaste))));
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let ctx = ui.ctx();
        let _ = crate::menus::invoke(&mut app, ctx, "edit.paste", json!({"as":"newLayer"}));
    });
    output.textures_delta.clear();
    assert!(!output.viewport_output.values().any(|o| o.commands.iter().any(|c| matches!(c, egui::ViewportCommand::RequestPaste))));
}
#[test]
fn styled_clipboard_focused_panel_field_receives_menu_clipboard_commands() {
    let (app, id, _) = fixture("Keep canvas");
    let mut h = egui_kittest::Harness::builder().build_ui_state(
        |ui, app: &mut ImagenorApp| {
            let mut value = String::from("Panel text");
            ui.add(egui::TextEdit::singleline(&mut value).id_salt("clipboard-panel")).request_focus();
            if ui.ctx().text_edit_focused() {
                crate::menus::invoke(app, ui.ctx(), "edit.cut", json!({})).unwrap();
            }
        },
        app,
    );
    h.run_steps(3);
    assert_eq!(layer(h.state(), id).text, "Keep canvas");
    assert!(h.state().ui.styled_text_clipboard.is_none());
    assert!(h.output().viewport_output.values().any(|o| o.commands.iter().any(|c| matches!(c, egui::ViewportCommand::RequestCut))));
}
