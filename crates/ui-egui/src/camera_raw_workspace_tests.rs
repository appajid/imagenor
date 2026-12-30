use super::*;
fn setting(exposure: f32, tint: f32) -> Settings {
    Settings { params: CameraRaw { exposure, tint, ..Default::default() }, demosaic: Demosaic::Ahd }
}
fn item(exposure: f32) -> Item {
    let current = setting(exposure, 0.0);
    Item { opening: current.clone(), defaults: setting(0.5, 0.0), current }
}
fn workspace() -> Workspace {
    Workspace::new(vec![item(0.0), item(1.0), item(2.0), item(3.0)]).unwrap()
}
#[test]
fn modified_selection_keeps_the_shown_raw_and_plain_click_shows_one() {
    let mut w = workspace();
    assert!(!w.click(2, false, true).unwrap());
    assert_eq!(w.selected(), vec![0, 2]);
    assert_eq!(w.shown(), 0);
    w.click(3, true, false).unwrap();
    assert_eq!(w.selected(), vec![0, 1, 2, 3]);
    w.click(0, false, true).unwrap();
    assert!(w.selected().contains(&0));
    w.click(2, false, true).unwrap();
    assert_eq!(w.selected(), vec![0, 1, 3]);
    assert!(w.click(1, false, false).unwrap());
    assert_eq!(w.selected(), vec![1]);
    assert_eq!(w.shown(), 1);
}
#[test]
fn invalid_selection_is_atomic_and_select_all_reaches_every_image() {
    let mut w = workspace();
    let before = w.selected();
    assert!(w.select(&[usize::MAX]).is_err());
    assert_eq!(w.selected(), before);
    w.select_all();
    assert_eq!(w.selected(), vec![0, 1, 2, 3]);
}
#[test]
fn selected_edits_copy_only_changed_fields_and_undo_across_focus() {
    let mut w = workspace();
    w.select(&[1, 2]).unwrap();
    let mut next = setting(2.5, 0.0);
    next.params.contrast = 12.0;
    w.edit_shown(next).unwrap();
    assert_eq!(w.items()[3].current.params.exposure, 3.0);
    for i in 0..3 {
        assert_eq!(w.items()[i].current.params.exposure, 2.5);
    }
    w.click(3, false, false).unwrap();
    assert!(w.undo());
    for i in 0..4 {
        assert_eq!(w.items()[i].current.params.exposure, i as f32);
    }
    assert!(w.redo());
    assert_eq!(w.items()[1].current.params.contrast, 12.0);
}
#[test]
fn synchronization_subsets_preserve_the_other_images_unique_settings() {
    let mut w = workspace();
    w.select_all();
    w.items[1].current.params.tint = 30.0;
    let copy = w.copy(&[Group::Light], false).unwrap();
    w.paste(&copy).unwrap();
    assert_eq!(w.items[1].current.params.tint, 30.0);
    assert_eq!(w.items[1].current.params.exposure, 0.0);
    assert!(w.undo());
    assert_eq!(w.items[1].current.params.exposure, 1.0);
}
#[test]
fn resets_use_each_images_open_and_default_values() {
    let mut w = workspace();
    w.select_all();
    w.edit_shown(setting(4.0, 0.0)).unwrap();
    w.reset(true).unwrap();
    for (i, item) in w.items[..4].iter().enumerate() {
        assert_eq!(item.current.params.exposure, i as f32);
    }
    w.reset(false).unwrap();
    assert!(w.items.iter().all(|i| i.current.params.exposure == 0.5));
    assert!(w.undo());
    assert_eq!(w.items[2].current.params.exposure, 2.0);
}
#[test]
fn modified_copy_compares_with_the_shown_images_own_defaults() {
    let w = workspace();
    let copy = w.copy(&[Group::Light], true).unwrap();
    assert_eq!(copy.fields, BTreeSet::from(["exposure".into()]));
}
#[test]
fn invalid_copy_and_curve_paste_leave_every_image_unchanged() {
    let mut w = workspace();
    w.select_all();
    assert!(w.copy(&[Group::Crop], false).is_err());
    let before = w.snapshot().items;
    let copy = Copied { source: CameraRaw { point_curve: vec![[0.8, 0.0], [0.2, 1.0]], ..Default::default() }, fields: BTreeSet::from(["pointCurve".into()]) };
    assert!(w.paste(&copy).is_err());
    assert_eq!(w.snapshot().items, before);
    assert!(w.undo.is_empty());
}
#[test]
fn all_editable_native_fields_belong_to_one_supported_group() {
    let mut fields = BTreeSet::new();
    for group in Group::ALL {
        for field in group.fields() {
            assert!(fields.insert(*field), "duplicate {field}");
        }
    }
    let raw = serde_json::to_value(CameraRaw::default()).unwrap();
    for key in raw.as_object().unwrap().keys() {
        if !matches!(key.as_str(), "pixelScale" | "encodingGamma") {
            assert!(fields.contains(key.as_str()), "unmapped {key}");
        }
    }
}
#[test]
fn a_new_raw_joins_history_without_being_rewritten_by_earlier_undo() {
    let mut w = workspace();
    w.select_all();
    w.edit_shown(setting(4.0, 0.0)).unwrap();
    w.append(item(-1.0)).unwrap();
    assert!(w.undo());
    assert_eq!(w.items[4].current.params.exposure, -1.0);
    assert_eq!(w.items[1].current.params.exposure, 1.0);
    assert!(w.redo());
    assert_eq!(w.items[4].current.params.exposure, -1.0);
}
#[test]
fn shared_history_has_bounded_steps_and_retained_bytes() {
    let mut w = workspace();
    w.select_all();
    for i in 0..100 {
        w.edit_shown(setting((i % 10) as f32 / 2.0, 0.0)).unwrap();
    }
    assert!(w.undo.len() <= HISTORY_STEPS);
    assert!(w.history_bytes <= MAX_HISTORY);
    while w.undo() {
        assert!(w.history_bytes <= MAX_HISTORY);
    }
    while w.redo() {
        assert!(w.history_bytes <= MAX_HISTORY);
    }
    w.edit_shown(setting(-1.0, 0.0)).unwrap();
    assert!(w.redo.is_empty());
}
#[test]
fn previous_settings_apply_only_to_the_selected_images() {
    let mut w = workspace();
    w.select(&[2]).unwrap();
    let previous = CameraRaw { exposure: -2.0, temperature: 25.0, ..Default::default() };
    w.previous(&previous).unwrap();
    assert_eq!(w.items[0].current.params.exposure, -2.0);
    assert_eq!(w.items[2].current.params.temperature, 25.0);
    assert_eq!(w.items[1].current.params.exposure, 1.0);
}
#[test]
fn filmstrip_admission_refuses_empty_and_excess_images() {
    assert!(Workspace::new(vec![]).is_err());
    assert!(Workspace::new(vec![item(0.0); MAX_ITEMS + 1]).is_err());
    let mut w = Workspace::new(vec![item(0.0); MAX_ITEMS]).unwrap();
    assert!(w.append(item(1.0)).is_err());
    assert_eq!(w.items().len(), MAX_ITEMS);
}
