//! Concurrent JSON preferences must merge each RGB swatch with its native separation atomically.
use imagenor_engine::{ToolState, prefs::merge_tool_colors};
use serde_json::{Value, json};
fn base() -> Value {
    let mut colors = ToolState::saved_colors([ToolState::PIXEL_COLORS, ToolState::MASK_COLORS], &[]);
    colors["cmykRoles"] = json!([[null, null], [null, null]]);
    colors
}
#[test]
fn independent_foreground_background_and_mask_choices_survive_merge() {
    let base = base();
    let mut local = base.clone();
    let mut remote = base.clone();
    let fg = [0.125, 0.25, 0.5];
    let bg = [0.875, 0.75, 0.625];
    local["foreground"] = json!([fg[0], fg[1], fg[2], 1.]);
    local["cmykRoles"][0][0] = json!([fg, [0.75, 0.25, 0., 0.]]);
    remote["background"] = json!([bg[0], bg[1], bg[2], 1.]);
    remote["cmykRoles"][0][1] = json!([bg, [0., 0., 0., 0.75]]);
    remote["cmykRoles"][1][0] = json!([[1., 1., 1.], [0.125, 0.25, 0.5, 0.75]]);
    let merged = merge_tool_colors(&base, &local, &remote);
    assert_eq!(merged["foreground"], local["foreground"]);
    assert_eq!(merged["cmykRoles"][0][0], local["cmykRoles"][0][0]);
    assert_eq!(merged["background"], remote["background"]);
    assert_eq!(merged["cmykRoles"][0][1], remote["cmykRoles"][0][1]);
    assert_eq!(merged["cmykRoles"][1][0], remote["cmykRoles"][1][0]);
}
#[test]
fn stale_ink_only_edit_cannot_attach_to_another_windows_new_rgb() {
    let base = base();
    let mut local = base.clone();
    let mut remote = base.clone();
    local["cmykRoles"][0][0] = json!([[0., 0., 0.], [0.75, 0.25, 0., 0.]]);
    remote["foreground"] = json!([1., 0., 0., 1.]);
    remote["cmykRoles"][0][0] = json!([[1., 0., 0.], [0., 1., 1., 0.]]);
    let merged = merge_tool_colors(&base, &local, &remote);
    assert_eq!(merged["foreground"], remote["foreground"]);
    assert_eq!(merged["cmykRoles"][0][0], remote["cmykRoles"][0][0]);
}
#[test]
fn same_rgb_choices_stay_distinct_by_role_after_storage_normalization() {
    let base = base();
    let mut local = base.clone();
    let mut remote = base.clone();
    local["foreground"] = json!([0., 0., 0., 1.]);
    local["cmykRoles"][0][0] = json!([[0., 0., 0.], [0., 0., 0., 1.]]);
    remote["background"] = json!([0., 0., 0., 1.]);
    remote["cmykRoles"][0][1] = json!([[0., 0., 0.], [0.5, 0.5, 0.5, 1.]]);
    let merged = merge_tool_colors(&base, &local, &remote);
    assert_ne!(merged["cmykRoles"][0][0], merged["cmykRoles"][0][1]);
    assert_eq!(merged["cmykRoles"][0][0], local["cmykRoles"][0][0]);
    assert_eq!(merged["cmykRoles"][0][1], remote["cmykRoles"][0][1]);
    let restored = merge_tool_colors(&merged, &merged, &merged);
    assert_eq!(restored["cmykRoles"], merged["cmykRoles"]);
}
