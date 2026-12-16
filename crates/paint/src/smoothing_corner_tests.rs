use super::*;

/// The sharpest turn, in degrees, between consecutive dab-to-dab steps.
fn sharpest_turn(dabs: &[Dab]) -> f64 {
    let steps: Vec<(f64, f64)> =
        dabs.windows(2).map(|w| (w[1].center.x - w[0].center.x, w[1].center.y - w[0].center.y)).filter(|(x, y)| x.hypot(*y) > 1e-6).collect();
    steps.windows(2).map(|w| (w[0].0 * w[1].1 - w[0].1 * w[1].0).atan2(w[0].0 * w[1].0 + w[0].1 * w[1].1).abs().to_degrees()).fold(0.0, f64::max)
}

/// A fast circle the pointer reported only 12 times (8 ms apart, 30° per sample).
fn fast_circle() -> Vec<StrokePoint> {
    sparse_circle(8.0)
}

/// A circle the pointer reported only 12 times, `ms` apart (30°, 41 px per sample).
fn sparse_circle(ms: f64) -> Vec<StrokePoint> {
    (0..=12)
        .map(|i| {
            let a = f64::from(i) * std::f64::consts::TAU / 12.0;
            StrokePoint { time: f64::from(i) * ms, ..StrokePoint::new(100.0 + 80.0 * a.cos(), 100.0 + 80.0 * a.sin(), 1.0) }
        })
        .collect()
}

/// `pts`, then the pointer held still at the last one for a second (the canvas repeats a held
/// pointer's point every frame), so Stroke Catch-Up can bring the lagging brush in (#11888).
fn held(mut pts: Vec<StrokePoint>) -> Vec<StrokePoint> {
    let last = *pts.last().expect("a point");
    pts.extend((1..=60).map(|i| StrokePoint { time: last.time + f64::from(i) * 16.0, ..last }));
    pts
}

#[test]
fn smoothing_rounds_the_corners_of_a_fast_stroke_where_it_keeps_turning() {
    // #2138: with Smoothing ticked, a fast curve is drawn as a curve, not a polygon through the
    // pointer samples. Unticked, the samples are still joined by straight lines. Above 0 % the
    // smoothed path is rounded where it keeps turning one way, as in the reference application,
    // and a zigzag, turning left and right in turn, keeps its corners.
    let b = |enabled, amount, catch_up_on_end| BrushSettings {
        size: 10.0,
        spacing: 0.1,
        smoothing: Smoothing { enabled, amount, catch_up_on_end, ..Default::default() },
        ..brush()
    };
    let polygon = sharpest_turn(&dabs_of(&b(false, 0.0, true), &fast_circle()));
    assert!(polygon > 25.0, "smoothing off keeps the corners ({polygon:.1}°)");
    let zigzag: Vec<StrokePoint> =
        (0..=8).map(|i| StrokePoint { time: f64::from(i) * 16.0, ..StrokePoint::new(f64::from(i) * 40.0, if i % 2 == 0 { 0.0 } else { 60.0 }, 1.0) }).collect();
    for amount in [0.05, 0.2] {
        let round = sharpest_turn(&dabs_of(&b(true, amount, false), &held(sparse_circle(50.0))));
        assert!(round < 8.0, "Smoothing {amount}: the circle is rounded ({round:.1}°)");
        let corners = sharpest_turn(&dabs_of(&b(true, amount, false), &zigzag));
        assert!(corners > 20.0, "Smoothing {amount}: the zigzag keeps its corners ({corners:.1}°)");
    }
    {
        let amount = 0.0;
        // Without the end catch-up, which jumps straight to the last pointer position. Samples
        // 41 px apart, 50 ms; then the pointer holds still.
        let d = dabs_of(&b(true, amount, false), &held(sparse_circle(50.0)));
        // Net angle about the circle centre (100, 100), unwrapped per step.
        let swept: f64 = d
            .windows(2)
            .map(|w| {
                let at = |c: &Dab| (c.center.y - 100.0).atan2(c.center.x - 100.0);
                let step = at(&w[1]) - at(&w[0]);
                if step > std::f64::consts::PI {
                    step - std::f64::consts::TAU
                } else if step < -std::f64::consts::PI {
                    step + std::f64::consts::TAU
                } else {
                    step
                }
            })
            .sum::<f64>()
            .abs();
        assert!(swept > std::f64::consts::PI, "Smoothing {amount}: the stroke sweeps only {:.0}° of the circle", swept.to_degrees());
        let turn = sharpest_turn(&d);
        assert!(turn < 6.0, "Smoothing {amount}: the sharpest turn between dabs is {turn:.1}°");
        // With it, the stroke still ends at the last pointer position.
        let (end, last) = (dabs_of(&b(true, amount, true), &fast_circle()).last().map(|d| d.center), fast_circle()[12]);
        assert!(end.is_some_and(|c| (c.x - last.x).hypot(c.y - last.y) < 1.0), "Smoothing {amount}: ends at {end:?}");
    }
}

#[test]
fn rounded_corners_keep_a_straight_stroke_straight_and_evenly_spaced() {
    let pts: Vec<_> = (0..=10).map(|i| StrokePoint { time: f64::from(i) * 8.0, ..StrokePoint::new(f64::from(i) * 20.0, 50.0, 1.0) }).collect();
    let on = BrushSettings { size: 10.0, spacing: 0.25, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let d = dabs_of(&on, &pts);
    assert!(d.iter().all(|d| (d.center.y - 50.0).abs() < 1e-4), "dabs stay on the line");
    let gaps: Vec<f64> = d.windows(2).map(|w| w[1].center.x - w[0].center.x).collect();
    assert!(gaps.iter().all(|g| (g - 2.5).abs() < 1e-6), "spacing is kept: {gaps:?}");
    assert!((d.last().map_or(0.0, |d| d.center.x) - 200.0).abs() < 2.5, "reaches the end");
}

#[test]
fn rounded_corners_run_one_sample_behind_a_moving_pointer_and_catch_up_when_it_holds_or_lifts() {
    // The arc into the newest sample waits for the sample after it, which decides its heading
    // (#2138). While the pointer moves, the stroke is drawn one sample behind it, on top of
    // Smoothing's own lag (none here, at 0 %). The brush tools hide that by previewing the
    // waiting arc as their tail; the tools that can't preview a tail (Dodge, Burn, Sponge, Blur,
    // Sharpen, Smudge) show it. A held pointer (its point repeated) and lifting the pen (finish)
    // each draw the waiting arc at once. The three are checked apart.
    let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let pts = fast_circle();
    let reaches = |d: &[Dab], p: &StrokePoint| d.iter().any(|d| (d.center.x - p.x).hypot(d.center.y - p.y) < 1.5);
    let new = || (crate::dynamics::DabGenerator::new(&b, 1.0), Vec::new(), Vec::new());

    // Moving: each new sample draws up to the one before it, not to itself (the 12th closes the
    // circle on the first, which is drawn already).
    let (mut g, mut d, mut dual) = new();
    for (k, p) in pts.iter().enumerate() {
        g.push(std::slice::from_ref(p), &mut d, &mut dual);
        if (2..12).contains(&k) {
            assert!(reaches(&d, &pts[k - 1]), "moving: sample {} is drawn once sample {k} arrives", k - 1);
            assert!(!reaches(&d, p), "moving: sample {k} waits for the next one");
        }
    }

    // Held: the same point again, later, draws the waiting arc.
    let (mut g, mut d, mut dual) = new();
    g.push(&pts[..=6], &mut d, &mut dual);
    assert!(!reaches(&d, &pts[6]), "held: not drawn before the pointer holds");
    g.push(&[StrokePoint { time: pts[6].time + 16.0, ..pts[6] }], &mut d, &mut dual);
    assert!(reaches(&d, &pts[6]), "held: a repeated point draws the arc into it");

    // Lifted: finish draws the last arc, and the stroke is the one the commit paints. (Up to
    // sample 11: the 12th lands on the first, which is drawn already.)
    let part = &pts[..12];
    let (mut g, mut d, mut dual) = new();
    g.push(part, &mut d, &mut dual);
    assert!(!reaches(&d, &part[11]), "lifted: the last arc waits until the pen lifts");
    g.finish(&mut d, &mut dual);
    assert!(reaches(&d, &part[11]), "lifted: finish draws the last arc");
    assert_eq!(d, dabs_of(&b, part), "lifted: live and committed dabs are the same");
}

#[test]
fn rounded_corners_are_the_same_however_the_points_arrive() {
    // The live stroke feeds points in frame-sized batches; the commit feeds them all at once.
    let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let pts = fast_circle();
    let whole = dabs_of(&b, &pts);
    for chunk in [1, 2, 5] {
        let mut g = crate::dynamics::DabGenerator::new(&b, 1.0);
        let (mut d, mut dual) = (Vec::new(), Vec::new());
        for c in pts.chunks(chunk) {
            g.push(c, &mut d, &mut dual);
        }
        g.finish(&mut d, &mut dual);
        assert_eq!(d.len(), whole.len(), "chunks of {chunk}");
        assert!(d.iter().zip(&whole).all(|(a, b)| a.center == b.center), "chunks of {chunk}");
    }
}

#[test]
fn rounded_corners_do_not_replay_a_long_build_up_pause() {
    // A long pause between two samples on a turn is one gap, which the airbrush's stalled-backlog
    // guard drops, not many arc pieces that each replay their share of it as Build-up dabs.
    let pts = [
        StrokePoint { time: 0.0, ..StrokePoint::new(0.0, 0.0, 1.0) },
        StrokePoint { time: 8.0, ..StrokePoint::new(60.0, 0.0, 1.0) },
        StrokePoint { time: 60_000.0, ..StrokePoint::new(60.0, 60.0, 1.0) },
    ];
    let b = |smooth| BrushSettings {
        size: 10.0,
        spacing: 0.25,
        build_up: true,
        build_up_rate: 20.0,
        smoothing: Smoothing { enabled: smooth, amount: 0.0, ..Default::default() },
        ..brush()
    };
    let (off, on) = (dabs_of(&b(false), &pts).len(), dabs_of(&b(true), &pts).len());
    assert!(on < off * 2, "smoothing on: {on} dabs, off: {off}");
}

#[test]
fn build_up_accumulates_on_a_smoothed_hold() {
    let b = |build_up| BrushSettings {
        build_up,
        build_up_rate: 20.0,
        flow: 0.05,
        size: 20.0,
        hardness: 1.0,
        smoothing: Smoothing { enabled: true, amount: 0.0, catch_up: true, ..Default::default() },
        ..brush()
    };
    let mut a = StrokePoint::new(50.0, 50.0, 1.0);
    a.time = 0.0;
    let z = StrokePoint { time: 2000.0, ..a };
    let (on, off) = (dabs_of(&b(true), &[a, z]).len(), dabs_of(&b(false), &[a, z]).len());
    assert!(on > off, "smoothed hold: build-up on {on} dabs, off {off}");
}

#[test]
fn rounded_corners_survive_hostile_points() {
    let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let pts = [
        StrokePoint::new(0.0, 0.0, 1.0),
        StrokePoint::new(f64::NAN, 5.0, 1.0),
        StrokePoint::new(1e300, -1e300, 1.0),
        StrokePoint::new(f64::INFINITY, 0.0, 1.0),
        StrokePoint::new(3.0, 3.0, 1.0),
        StrokePoint::new(3.0, 3.0, 1.0),
    ];
    let _ = dabs_of(&b, &pts);
}

#[test]
fn rounded_corners_settle_back_onto_a_straight_line() {
    // A sharp corner, then a long straight run sampled every 20 px: the arc's overshoot past the
    // corner dies out instead of swinging the line from side to side. At 0 % the corners are
    // still rounded but nothing lags, so this measures the curve alone: with any lag (#11888)
    // the brush cuts the corner and needs its own time to come back onto the line.
    let mut pts = vec![StrokePoint::new(0.0, 0.0, 1.0), StrokePoint::new(60.0, 0.0, 1.0)];
    pts.extend((1..=10).map(|i| StrokePoint::new(60.0, f64::from(i) * 20.0, 1.0)));
    let pts: Vec<_> = pts.into_iter().enumerate().map(|(i, p)| StrokePoint { time: i as f64 * 8.0, ..p }).collect();
    let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount: 0.0, ..Default::default() }, ..brush() };
    let d = dabs_of(&b, &pts);
    assert!(d.iter().any(|d| d.center.y >= 120.0), "the stroke reaches the straight tail");
    let off = |from: f64| d.iter().filter(|d| d.center.y >= from).map(|d| (d.center.x - 60.0).abs()).fold(0.0, f64::max);
    assert!(off(120.0) < 0.5, "the line is straight again after a few samples ({:.2} px off)", off(120.0));
}

#[test]
fn rounded_corners_bend_only_one_way_round_a_touchpad_circle() {
    // A fast circle drawn on a laptop touchpad, as the canvas recorded it: samples 6 to 16 ms and
    // 45 to 230 px apart, every one turning the same way. The stroke must too. Guessing the
    // heading at the newest sample put S-bends into the arcs, and the circle came out lumpy.
    let recorded = [
        (0.0, 459.0, 919.7),
        (6.2, 502.4, 792.2),
        (12.5, 620.5, 634.8),
        (28.9, 813.4, 467.6),
        (45.6, 1026.7, 361.0),
        (62.4, 1214.6, 319.6),
        (79.1, 1345.2, 345.1),
        (95.7, 1421.3, 418.5),
        (112.4, 1464.9, 549.3),
        (129.0, 1451.3, 722.8),
        (145.8, 1360.8, 911.2),
        (154.1, 1193.8, 1095.0),
        (162.3, 972.4, 1253.1),
        (178.9, 756.0, 1325.2),
        (195.6, 612.1, 1331.9),
        (212.3, 536.6, 1301.7),
    ];
    let pts: Vec<StrokePoint> = recorded.iter().map(|&(time, x, y)| StrokePoint { time, ..StrokePoint::new(x, y, 1.0) }).collect();
    for amount in [0.0, 0.05, 0.1, 0.5] {
        let b = BrushSettings { size: 10.0, spacing: 0.1, smoothing: Smoothing { amount, catch_up_on_end: false, ..Default::default() }, ..brush() };
        let d = dabs_of(&b, &pts);
        let steps: Vec<(f64, f64)> =
            d.windows(2).map(|w| (w[1].center.x - w[0].center.x, w[1].center.y - w[0].center.y)).filter(|(x, y)| x.hypot(*y) > 1e-6).collect();
        // The samples turn clockwise on screen (y down): a positive cross product.
        let against =
            steps.windows(2).map(|w| (w[0].0 * w[1].1 - w[0].1 * w[1].0).atan2(w[0].0 * w[1].0 + w[0].1 * w[1].1).to_degrees()).fold(0.0, |m: f64, t| m.min(t));
        let turned: f64 = steps.windows(2).map(|w| (w[0].0 * w[1].1 - w[0].1 * w[1].0).atan2(w[0].0 * w[1].0 + w[0].1 * w[1].1).to_degrees()).sum();
        assert!(steps.len() >= 3, "Smoothing {amount}: only {} dab steps drawn for the circle", steps.len());
        assert!(turned > 180.0, "Smoothing {amount}: the stroke turns only {turned:.0}° round the circle");
        assert!(against > -0.05, "Smoothing {amount}: a step turns {against:.2}° against the circle");
    }
}
