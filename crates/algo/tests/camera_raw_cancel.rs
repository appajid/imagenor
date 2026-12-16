//! Cancellation cannot change the output of a completed native RAW develop.
use imagenor_algo::camera_raw::{CameraRaw, develop_until};
use std::cell::Cell;
fn input() -> Vec<[f32; 4]> {
    (0..64 * 48)
        .map(|i| {
            let x = i % 64;
            let y = i / 64;
            [(x % 17) as f32 / 16., (y % 13) as f32 / 12., ((x + y) % 23) as f32 / 22., (i % 7) as f32 / 6.]
        })
        .collect()
}
fn settings() -> CameraRaw {
    CameraRaw {
        temperature: 8.,
        tint: -3.,
        exposure: 0.5,
        dehaze: 5.,
        highlights: -25.,
        shadows: 20.,
        contrast: 15.,
        texture: 5.,
        clarity: 6.,
        whites: 4.,
        blacks: -3.,
        vibrance: 10.,
        saturation: 7.,
        sharpen_amount: 15.,
        noise_luminance: 5.,
        noise_color: 3.,
        vignette_amount: -12.,
        grain_amount: 10.,
        seed: 17,
        ..Default::default()
    }
}
#[test]
fn camera_raw_cancel_completed_output_matches_frozen_pre_port_pipeline() {
    for line in include_str!("fixtures/camera_raw_before_cancellation.jsonl").lines() {
        let fixture: serde_json::Value = serde_json::from_str(line).unwrap();
        let float = fixture["float"].as_bool().unwrap();
        let original = input();
        let mut pixels = original.clone();
        assert!(develop_until(&mut pixels, 64, 48, &settings(), float, &|| false));
        for (row, index) in [0, 1, 13, 64, 513, 1024, 2047, 3071].into_iter().enumerate() {
            for channel in 0..4 {
                let expected = fixture["samples"][row][channel].as_f64().unwrap() as f32;
                assert!((pixels[index][channel] - expected).abs() < 3e-6, "float={float}, pixel={index}, channel={channel}");
            }
        }
        let mut weighted = [0f64; 4];
        let mut hash = 14695981039346656037u64;
        for (i, pixel) in pixels.iter().enumerate() {
            assert_eq!(pixel[3].to_bits(), original[i][3].to_bits());
            for (channel, value) in pixel.iter().enumerate() {
                weighted[channel] += f64::from(*value) * (i % 19 + 1) as f64;
                for byte in value.to_bits().to_le_bytes() {
                    hash ^= u64::from(byte);
                    hash = hash.wrapping_mul(1099511628211);
                }
            }
        }
        for (channel, value) in weighted.into_iter().enumerate() {
            let expected = fixture["weighted"][channel].as_f64().unwrap();
            assert!((value - expected).abs() < expected.abs().max(1.) * 2e-6);
        }
        if cfg!(target_arch = "aarch64") {
            assert_eq!(hash, fixture["hash"].as_u64().unwrap(), "native output stays bit-identical");
        }
    }
}
#[test]
fn camera_raw_cancel_before_first_stage_leaves_input_untouched() {
    let mut pixels = input();
    let before = pixels.clone();
    assert!(!develop_until(&mut pixels, 64, 48, &settings(), true, &|| true));
    assert_eq!(pixels, before);
}
#[test]
fn camera_raw_cancel_between_stages_reports_partial_output_without_touching_alpha() {
    let mut pixels = input();
    let before = pixels.clone();
    let polls = Cell::new(0);
    let stop = || {
        polls.set(polls.get() + 1);
        polls.get() >= 4
    };
    assert!(!develop_until(&mut pixels, 64, 48, &settings(), true, &stop));
    assert_ne!(pixels, before);
    assert!(pixels.iter().zip(&before).all(|(a, b)| a[3].to_bits() == b[3].to_bits()));
}
