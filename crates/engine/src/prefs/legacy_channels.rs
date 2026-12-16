//! Channel-key layout adapted from upstream #14859 and #23099.
use imagenor_color::ColorMode;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LegacyChannelLayout {
    Color,
    Gray,
}
pub fn legacy_channel_layout(mode: ColorMode) -> Option<LegacyChannelLayout> {
    match mode {
        ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Lab => Some(LegacyChannelLayout::Color),
        ColorMode::Grayscale => Some(LegacyChannelLayout::Gray),
        _ => None,
    }
}
pub fn legacy_channel_slot(layout: LegacyChannelLayout, digit: usize) -> Option<usize> {
    if digit > 9 {
        return None;
    }
    Some(match (layout, digit) {
        (_, 0) | (LegacyChannelLayout::Gray, 1) => 2,
        (LegacyChannelLayout::Color, n) => n + 2,
        (LegacyChannelLayout::Gray, n) => n + 1,
    })
}
pub fn legacy_channel_key(layout: LegacyChannelLayout, slot: usize) -> Option<String> {
    let digit = (1..=9).chain([0]).find(|&digit| legacy_channel_slot(layout, digit) == Some(slot))?;
    Some(if digit == 0 { "`".into() } else { digit.to_string() })
}
const TARGET: [&str; 9] = [
    "channel.target.slot3",
    "channel.target.slot4",
    "channel.target.slot5",
    "channel.target.slot6",
    "channel.target.slot7",
    "channel.target.slot8",
    "channel.target.slot9",
    "channel.target.slot10",
    "channel.target.slot11",
];
const LOAD: [&str; 9] = [
    "channel.load.slot3",
    "channel.load.slot4",
    "channel.load.slot5",
    "channel.load.slot6",
    "channel.load.slot7",
    "channel.load.slot8",
    "channel.load.slot9",
    "channel.load.slot10",
    "channel.load.slot11",
];
pub fn legacy_channel_shortcuts(layout: LegacyChannelLayout) -> Vec<(String, &'static str)> {
    let mut keys = Vec::new();
    for digit in 0..=9 {
        let Some(slot) = legacy_channel_slot(layout, digit) else { continue };
        let key = if digit == 0 { "`".into() } else { digit.to_string() };
        let pair = if slot == 2 {
            Some(("channel.target.composite", "select.loadLuminosity"))
        } else {
            slot.checked_sub(3).and_then(|i| Some((*TARGET.get(i)?, *LOAD.get(i)?)))
        };
        if let Some((target, load)) = pair {
            keys.push((format!("Cmd+{key}"), target));
            keys.push((format!("Cmd+Alt+{key}"), load));
        }
    }
    keys
}
pub fn replaced_by_legacy_channel_keys(id: &str) -> bool {
    matches!(id, "view.actualPixels" | "channel.target.composite" | "select.loadLuminosity")
        || id.starts_with("channel.target.slot")
        || id.starts_with("channel.load.slot")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mode_layout_slots_and_invalid_digits_are_bounded() {
        for mode in [ColorMode::Rgb, ColorMode::Cmyk, ColorMode::Lab] {
            assert_eq!(legacy_channel_layout(mode), Some(LegacyChannelLayout::Color));
        }
        assert_eq!(legacy_channel_layout(ColorMode::Grayscale), Some(LegacyChannelLayout::Gray));
        for mode in [ColorMode::Bitmap, ColorMode::Indexed, ColorMode::Multichannel, ColorMode::Duotone] {
            assert_eq!(legacy_channel_layout(mode), None);
        }
        for layout in [LegacyChannelLayout::Color, LegacyChannelLayout::Gray] {
            assert_eq!(legacy_channel_slot(layout, usize::MAX), None);
            assert_eq!(legacy_channel_slot(layout, 10), None);
            assert_eq!(legacy_channel_slot(layout, 0), Some(2));
            assert_eq!(legacy_channel_key(layout, 0), None);
        }
        assert_eq!(legacy_channel_slot(LegacyChannelLayout::Color, 9), Some(11));
        assert_eq!(legacy_channel_slot(LegacyChannelLayout::Gray, 9), Some(10));
        assert_eq!(legacy_channel_key(LegacyChannelLayout::Gray, 2).as_deref(), Some("1"));
    }
    #[test]
    fn target_and_load_twins_include_backtick_and_all_nine_digits() {
        for layout in [LegacyChannelLayout::Color, LegacyChannelLayout::Gray] {
            let keys = legacy_channel_shortcuts(layout);
            assert_eq!(keys.len(), 20);
            assert!(keys.contains(&("Cmd+`".into(), "channel.target.composite")));
            assert!(keys.contains(&("Cmd+Alt+`".into(), "select.loadLuminosity")));
            assert!(keys.iter().all(|(_, id)| replaced_by_legacy_channel_keys(id)));
        }
        let keys = legacy_channel_shortcuts(LegacyChannelLayout::Color);
        assert!(keys.contains(&("Cmd+9".into(), "channel.target.slot11")));
        assert!(keys.contains(&("Cmd+Alt+2".into(), "channel.load.slot4")));
    }
}
