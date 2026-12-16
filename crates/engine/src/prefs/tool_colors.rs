//! Role-keyed JSON color normalization for concurrent preference merges.

use serde_json::{Value, json};

const ROLES: [(&str, usize, usize); 4] = [("foreground", 0, 0), ("background", 0, 1), ("maskForeground", 1, 0), ("maskBackground", 1, 1)];

pub(super) fn rgb_key(rgb: [f32; 3]) -> String {
    rgb.map(|v| format!("{:08x}", if v == 0.0 { 0 } else { v.to_bits() })).join("-")
}

pub(super) fn encode(value: &Value) -> Value {
    let defaults = crate::ToolState::saved_colors([crate::ToolState::PIXEL_COLORS, crate::ToolState::MASK_COLORS], &[]);
    let mut selections = serde_json::Map::new();
    for (key, pair, role) in ROLES {
        let rgba = serde_json::from_value::<[f32; 4]>(value.get(key).unwrap_or(&defaults[key]).clone()).ok().filter(|v| v.iter().all(|n| n.is_finite()));
        let rgb = rgba.map(|v| [v[0], v[1], v[2]]);
        let association = value.get("cmykRoles").and_then(|v| v.get(pair)).and_then(|v| v.get(role));
        let explicit = association
            .and_then(|v| v.get(0).and_then(|v| serde_json::from_value::<[f32; 3]>(v.clone()).ok()).filter(|v| Some(*v) == rgb).and_then(|_| v.get(1)))
            .cloned();
        let legacy = || {
            value.get("cmykPicks").and_then(Value::as_array).into_iter().flatten().rev().find_map(|v| {
                let key = serde_json::from_value::<[f32; 3]>(v.get(0)?.clone()).ok()?;
                (Some(key) == rgb).then(|| v.get(1).cloned()).flatten()
            })
        };
        let inks = explicit
            .or_else(|| (!value.get("cmykRoles").is_some_and(Value::is_array)).then(legacy).flatten())
            .and_then(|v| serde_json::from_value::<[f32; 4]>(v).ok())
            .filter(|v| v.iter().all(|n| (0.0..=1.0).contains(n)))
            .map(|v| json!(v))
            .unwrap_or_else(|| json!([]));
        let association_key = rgb_key(rgb.unwrap_or_default());
        let mut links = value.get("savedRoleInks").and_then(|v| v.get(key)).and_then(Value::as_object).cloned().unwrap_or_default();
        links.insert(association_key, inks);
        selections.insert(key.into(), json!({"color":rgba.map(|v| json!(v)).unwrap_or_else(|| defaults[key].clone()), "inks":links}));
    }
    // Retain the keys read from disk for the color merge's known-key bookkeeping.
    // A fresh tool choice writes a bounded map, so older keys are removed rather than treated as unknown.
    let mut picks = value.get("savedPickEntries").and_then(Value::as_object).cloned().unwrap_or_default();
    if let Some(entries) = value.get("cmykPicks").and_then(Value::as_array) {
        for (order, entry) in entries.iter().enumerate() {
            let Ok((rgb, inks)) = serde_json::from_value::<([f32; 3], [f32; 4])>(entry.clone()) else { continue };
            if rgb.iter().any(|v| !v.is_finite()) || inks.iter().any(|v| !(0.0..=1.0).contains(v)) {
                continue;
            }
            let key = rgb_key(rgb);
            let rank = value.get("cmykPickOrder").and_then(|v| v.get(&key)).and_then(Value::as_u64).filter(|v| *v <= i64::MAX as u64).unwrap_or(order as u64);
            picks.insert(key, json!({"value":[json!(rgb), json!(inks)], "order":rank}));
        }
    }
    json!({"selections":selections, "picks":picks})
}

pub(super) fn decode(value: Value) -> Value {
    let Some(selections) = value.get("selections").and_then(Value::as_object) else { return value };
    let mut decoded = crate::ToolState::saved_colors([crate::ToolState::PIXEL_COLORS, crate::ToolState::MASK_COLORS], &[]);
    let mut roles = [[Value::Null, Value::Null], [Value::Null, Value::Null]];
    let mut saved_links = serde_json::Map::new();
    for (key, pair, role) in ROLES {
        let Some(selection) = selections.get(key) else { continue };
        let Some(rgba) = selection.get("color").and_then(|v| serde_json::from_value::<[f32; 4]>(v.clone()).ok()).filter(|v| v.iter().all(|n| n.is_finite()))
        else {
            continue;
        };
        decoded[key] = json!(rgba);
        if let Some(links) = selection.get("inks") {
            saved_links.insert(key.into(), links.clone());
        }
        if let Some(inks) = selection
            .get("inks")
            .and_then(|v| v.get(rgb_key([rgba[0], rgba[1], rgba[2]])))
            .and_then(|v| serde_json::from_value::<[f32; 4]>(v.clone()).ok())
            .filter(|v| v.iter().all(|n| n.is_finite() && (0.0..=1.0).contains(n)))
        {
            roles[pair][role] = json!([[rgba[0], rgba[1], rgba[2]], inks]);
        }
    }
    decoded["cmykRoles"] = json!(roles);
    decoded["savedRoleInks"] = Value::Object(saved_links);
    decoded["savedPickEntries"] = value.get("picks").cloned().unwrap_or_else(|| json!({}));
    let mut picks: Vec<_> = value
        .get("picks")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(key, entry)| {
            let (rgb, inks) = serde_json::from_value::<([f32; 3], [f32; 4])>(entry.get("value")?.clone()).ok()?;
            (rgb.iter().all(|v| v.is_finite()) && inks.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)))
                .then(|| (entry.get("order").and_then(Value::as_u64).unwrap_or(0), key, json!([rgb, inks])))
        })
        .collect();
    picks.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    let extra = picks.len().saturating_sub(crate::ToolState::CMYK_PICKS);
    let mut order = serde_json::Map::new();
    let entries = picks
        .into_iter()
        .skip(extra)
        .map(|(rank, key, pick)| {
            order.insert(key.clone(), json!(rank));
            pick
        })
        .collect();
    decoded["cmykPicks"] = Value::Array(entries);
    decoded["cmykPickOrder"] = Value::Object(order);
    decoded
}
