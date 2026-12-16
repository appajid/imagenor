use imagenor_doc::{LayerContent, LayerId, SmartFilter};
use imagenor_engine::Session;
use imagenor_geom::Rect;
use serde_json::json;
const COMMAND: &str = "layer.smartObjects.convertToLayers";
fn fixture(mode: &str, depth: u32, layers: usize, group: bool) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":48,"height":32,"mode":mode,"depth":depth,"background":"transparent"})).unwrap();
    let mut ids = Vec::new();
    for i in 0..layers {
        let id = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        ids.push(id);
        s.edit("setup", |doc, _| {
            let ink: &[f32] = if mode == "cmyk" { &[0.8, 0.2, 0.05, 0.1, 0.65] } else { &[1., 0., 0., 1.] };
            let x = 4 + 20 * i as i32;
            doc.layer_mut(LayerId(id)).unwrap().surface_mut().unwrap().fill_rect(Rect::new(x, 8, x + 12, 24), ink);
            Ok(())
        })
        .unwrap();
    }
    for (i, id) in ids.iter().enumerate() {
        s.execute("layer.select", json!({"layer":id,"mode":if i==0 {"replace"} else {"add"}})).unwrap();
    }
    if group {
        s.execute("layer.new.groupFromLayers", json!({})).unwrap();
    }
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius":3})).unwrap();
    s
}
fn flat(s: &Session) -> Vec<[f32; 4]> {
    imagenor_compose::flatten(&s.active().unwrap().doc).px
}
fn diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0., f32::max)
}
fn any_smart(s: &Session) -> bool {
    s.active().unwrap().doc.walk().into_iter().any(|(_, _, l)| matches!(&l.content, LayerContent::Smart(_)))
}
#[test]
fn convert_filters_retained_pixels_native_inks_alpha_and_undo_are_exact_at_every_depth() {
    for mode in ["rgb", "cmyk"] {
        for depth in [8, 16, 32] {
            let mut s = fixture(mode, depth, 1, false);
            let before = s.active().unwrap().doc.clone();
            let id = s.active().unwrap().active_layer.unwrap();
            let LayerContent::Smart(sm) = &before.layer(id).unwrap().content else { panic!() };
            let expected = sm.cache.as_ref().unwrap().clone();
            let composite = flat(&s);
            let reply = s.execute(COMMAND, json!({"retainFilters":true})).unwrap();
            assert_eq!(reply["discardedSmartFilters"], 0, "{mode} {depth}");
            let new_id = LayerId(reply["layer"].as_u64().unwrap());
            let LayerContent::Raster(surface) = &s.active().unwrap().doc.layer(new_id).unwrap().content else { panic!() };
            assert_eq!(surface, &expected, "native cache must not take an RGB round trip: {mode} {depth}");
            assert!(diff(&flat(&s), &composite) < 2e-6, "{mode} {depth}");
            assert!(!any_smart(&s));
            assert!(s.undo());
            assert_eq!(*s.active().unwrap().doc, *before);
        }
    }
}
#[test]
fn convert_filters_absent_false_and_null_keep_the_existing_drop_behavior() {
    for params in [json!({}), json!({"retainFilters":false}), json!({"retainFilters":null})] {
        let mut s = fixture("rgb", 8, 1, false);
        let before = flat(&s);
        let reply = s.execute(COMMAND, params).unwrap();
        assert_eq!(reply["discardedSmartFilters"], 1);
        assert!(diff(&flat(&s), &before) > 0.1);
    }
}
#[test]
fn convert_filters_multi_layer_and_group_sources_unpack_and_report_drops() {
    for group in [false, true] {
        let mut s = fixture("rgb", 8, 2, group);
        let before = s.active().unwrap().doc.clone();
        let reply = s.execute(COMMAND, json!({"retainFilters":true})).unwrap();
        assert_eq!(reply["discardedSmartFilters"], 1);
        assert!(!any_smart(&s));
        assert!(s.active().unwrap().doc.walk().into_iter().any(|(_, _, l)| l.is_group()));
        assert!(s.undo());
        assert_eq!(*s.active().unwrap().doc, *before);
    }
}
#[test]
fn convert_filters_hidden_filter_is_not_baked_and_is_reported_as_dropped() {
    let mut s = fixture("rgb", 8, 1, false);
    s.execute("layer.smartFilter.setVisible", json!({"index":0,"visible":false})).unwrap();
    let before = flat(&s);
    let reply = s.execute(COMMAND, json!({"retainFilters":true})).unwrap();
    assert_eq!(reply["discardedSmartFilters"], 1);
    assert!(diff(&flat(&s), &before) < 2e-6);
}
#[test]
fn convert_filters_bad_flags_reject_before_mutation() {
    let mut s = fixture("rgb", 8, 1, false);
    let before = s.active().unwrap().doc.clone();
    for value in [json!(1), json!("true"), json!([]), json!({})] {
        let error = s.execute(COMMAND, json!({"retainFilters":value})).unwrap_err();
        assert!(error.to_string().contains("retainFilters"));
        assert_eq!(*s.active().unwrap().doc, *before);
    }
}
#[test]
fn convert_filters_missing_cache_and_unrenderable_filter_fall_back_with_a_drop_count() {
    let mut s = fixture("rgb", 8, 1, false);
    s.edit("unrenderable fixture", |doc, id| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(id.unwrap()).unwrap().content else { panic!() };
        sm.cache = None;
        sm.smart_filters.push(SmartFilter {
            command: "filter.unavailableSynthetic".into(),
            params: json!({}),
            blend: imagenor_doc::BlendMode::Normal,
            opacity: 1.,
            visible: true,
        });
        Ok(())
    })
    .unwrap();
    let reply = s.execute(COMMAND, json!({"retainFilters":true})).unwrap();
    assert_eq!(reply["discardedSmartFilters"], 2);
    assert!(!any_smart(&s));
}
#[test]
fn convert_filters_warning_reset_only_clears_registered_skip_flags() {
    let mut s = fixture("rgb", 8, 1, false);
    let doc = s.active().unwrap().doc.clone();
    s.edit_prefs(|prefs| {
        prefs.dialogs.insert("layer.smartObjects.convertToLayers.smartFilters".into(), json!({"skip":true,"retainFilters":false}));
        prefs.dialogs.insert("image.mode.grayscale.discard".into(), json!({"skip":true}));
        prefs.dialogs.insert("layer.delete.confirmation".into(), json!({"skip":false}));
        prefs.dialogs.insert("synthetic.otherDialog".into(), json!({"skip":true,"radius":5}));
    });
    let journal = s.journal.clone();
    let reply = s.execute(imagenor_engine::prefs::RESET_WARNING_DIALOGS, json!({})).unwrap();
    assert_eq!(reply["reset"], 2);
    assert_eq!(s.journal, journal);
    assert_eq!(*s.active().unwrap().doc, *doc);
    assert_eq!(s.prefs().dialogs["layer.smartObjects.convertToLayers.smartFilters"], json!({"skip":false,"retainFilters":false}));
    assert_eq!(s.prefs().dialogs["image.mode.grayscale.discard"], json!({"skip":false}));
    assert_eq!(s.prefs().dialogs["synthetic.otherDialog"], json!({"skip":true,"radius":5}));
}
