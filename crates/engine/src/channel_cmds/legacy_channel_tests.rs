use super::*;
use imagenor_color::SampleType;
fn session(mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":8,"height":8,"mode":mode,"depth":depth})).unwrap();
    s
}
#[test]
fn preference_is_default_off_roundtrips_and_rejects_wrong_types() {
    let mut s = Session::new();
    assert!(!s.prefs().use_legacy_channel_shortcuts);
    s.execute("prefs.set", json!({"path":"useLegacyChannelShortcuts","value":true})).unwrap();
    let stored = serde_json::to_value(s.prefs()).unwrap();
    let decoded: crate::prefs::Preferences = serde_json::from_value(stored).unwrap();
    assert!(decoded.use_legacy_channel_shortcuts);
    let old: crate::prefs::Preferences = serde_json::from_value(json!({"shortcuts":{}})).unwrap();
    assert!(!old.use_legacy_channel_shortcuts);
    for value in [json!("true"), json!(1), json!([]), Value::Null] {
        assert!(s.execute("prefs.set", json!({"path":"useLegacyChannelShortcuts","value":value})).is_err());
        assert!(s.prefs().use_legacy_channel_shortcuts);
    }
}
#[test]
fn native_modes_and_depths_load_alpha_slots_with_one_undo_and_redo() {
    for mode in ["rgb", "cmyk", "lab", "gray"] {
        for depth in [8, 16, 32] {
            let mut s = session(mode, depth);
            s.edit("alpha", |doc, _| {
                let fmt = PixelFormat::new(ColorMode::Grayscale, doc.depth, false);
                doc.channels.push(AlphaChannel::new("alpha", Surface::with_default(fmt, &[0.75])));
                Ok(())
            })
            .unwrap();
            let colors = color_count(&s.active().unwrap().doc);
            let shown = if colors > 1 { colors } else { 0 };
            let slot = 3 + shown;
            s.execute(&format!("channel.target.slot{slot}"), json!({})).unwrap();
            assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(0));
            let result = s.execute(&format!("channel.load.slot{slot}"), json!({})).unwrap();
            assert_eq!(result["noPixelsAbove50Percent"], false);
            let before = s.active().unwrap().doc.selection.as_ref().unwrap().pixel(2, 2);
            assert!((before[0] - 0.75).abs() < 0.01, "{mode}/{depth}");
            s.execute("edit.undo", json!({})).unwrap();
            assert!(s.active().unwrap().doc.selection.is_none());
            s.execute("edit.redo", json!({})).unwrap();
            assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().pixel(2, 2), before);
        }
    }
}
#[test]
fn extra_slots_target_and_load_without_unsigned_underflow() {
    let mut s = session("rgb", 8);
    s.edit("alphas", |doc, _| {
        for i in 0..9 {
            doc.channels.push(AlphaChannel::new(format!("alpha{i}"), Surface::with_default(PixelFormat::GRAY8, &[0.8])));
        }
        Ok(())
    })
    .unwrap();
    for n in [10, 11] {
        s.execute(&format!("channel.target.slot{n}"), json!({})).unwrap();
        assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(n - 6));
        assert!(s.execute(&format!("channel.load.slot{n}"), json!({})).unwrap()["selected"].as_bool().unwrap());
    }
    for n in [0, 1, usize::MAX] {
        assert!(slot_target(&s.active().unwrap().doc, n).is_none());
    }
}
#[test]
fn missing_slots_and_empty_sessions_fail_gracefully() {
    let mut empty = Session::new();
    let mut s = session("rgb", 8);
    for n in 3..=11 {
        assert!(empty.execute(&format!("channel.load.slot{n}"), json!({})).is_err());
    }
    for n in [10, 11] {
        assert!(s.execute(&format!("channel.target.slot{n}"), json!({})).is_err());
        assert!(s.execute(&format!("channel.load.slot{n}"), json!({})).is_err());
    }
}
#[test]
fn weak_selection_scan_handles_virtual_masks_defaults_and_off_canvas_tiles() {
    let fmt = PixelFormat::new(ColorMode::Grayscale, SampleType::F32, false);
    let huge = Rect::new(0, 0, i32::MAX, i32::MAX);
    assert!(no_pixels_above_half(&Surface::with_default(fmt, &[0.25]), huge));
    assert!(!no_pixels_above_half(&Surface::with_default(fmt, &[1.]), huge));
    let mut mask = Surface::with_default(fmt, &[1.]);
    mask.fill_rect(Rect::new(0, 0, 256, 256), &[0.5]);
    assert!(no_pixels_above_half(&mask, Rect::new(0, 0, 256, 256)));
    assert!(!no_pixels_above_half(&mask, Rect::new(0, 0, 512, 512)));
    mask.fill_rect(Rect::new(12, 12, 13, 13), &[0.5001]);
    assert!(!no_pixels_above_half(&mask, Rect::new(0, 0, 256, 256)));
    let mut faint = Surface::with_default(fmt, &[0.25]);
    faint.fill_rect(Rect::new(-256, -256, 0, 0), &[1.]);
    assert!(no_pixels_above_half(&faint, Rect::new(0, 0, 512, 512)));
}
#[test]
fn luminosity_reports_faint_edges_but_ordinary_load_result_stays_compatible() {
    let mut s = session("rgb", 8);
    s.execute("edit.fill", json!({"color":"#404040"})).unwrap();
    let value = s.execute("select.loadLuminosity", json!({})).unwrap();
    assert_eq!(value["noPixelsAbove50Percent"], true);
    assert!(s.active().unwrap().doc.selection.is_some());
    let ordinary = s.execute("select.loadSelection", json!({"channel":"composite"})).unwrap();
    assert!(ordinary.get("noPixelsAbove50Percent").is_none());
}
