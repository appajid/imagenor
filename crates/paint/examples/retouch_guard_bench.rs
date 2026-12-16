//! Compare accepted 24 MP coverage with and without preflight, then time oversized rejection.
//! Run in release: cargo run --release -p imagenor-paint --example retouch_guard_bench
use imagenor_paint::retouch::{stroke_coverage, stroke_coverage_within};
use imagenor_paint::{BrushSettings, Stroke, StrokePoint};
use std::time::Instant;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let stroke = Stroke {
        brush: BrushSettings { pressure_size: false, spacing: 0.25, ..Default::default() },
        points: vec![StrokePoint::new(10.0, 10.0, 1.0), StrokePoint::new(5990.0, 3990.0, 1.0)],
    };
    for rep in 0..3 {
        let start = Instant::now();
        let before = stroke_coverage(&stroke);
        let baseline = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        let after = stroke_coverage_within(&stroke, 67_108_864).ok_or("24 MP stroke unexpectedly refused")?;
        let guarded = start.elapsed().as_secs_f64() * 1000.0;
        if before != after {
            return Err("preflight changed accepted stroke coverage".into());
        }
        if !(23_000_000..27_000_000).contains(&after.1.len()) {
            return Err("fixture is outside its expected 24 MP extent".into());
        }
        println!("rep={rep} dense_pixels={} previous_render_path_ms={baseline:.3} guarded_path_ms={guarded:.3} identical=true", after.1.len());
    }
    let huge = Stroke { points: vec![StrokePoint::new(-1e6, -1e6, 1.0), StrokePoint::new(1e6, 1e6, 1.0)], ..stroke };
    let start = Instant::now();
    for _ in 0..1000 {
        if stroke_coverage_within(std::hint::black_box(&huge), 67_108_864).is_some() {
            return Err("oversized stroke was accepted".into());
        }
    }
    println!("oversized_strokes=1000 elapsed_ms={:.3}", start.elapsed().as_secs_f64() * 1000.0);
    Ok(())
}
