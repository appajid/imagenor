#![cfg(test)]
use imagenor_cms::{Builtin, Intent, Profile, Transform};
use std::{hint::black_box, time::Instant};
const PIXELS: usize = 24_000_000;
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let label = &args[1];
    for destination in ["synthetic", "gracol"] {
        if args.get(3).is_some_and(|selected| selected != destination) {
            continue;
        }
        let p: Profile = if destination == "synthetic" {
            Builtin::CoatedCmyk.profile().clone()
        } else {
            (*imagenor_cms::bundled::find("gracol-2013-crpc6").unwrap().profile().unwrap()).clone()
        };
        for kind in ["repeating8", "random8", "random16", "random32", "from8-f32", "float24", "hdr32"] {
            if args.get(2).is_some_and(|selected| selected != kind) {
                continue;
            }
            let start = Instant::now();
            let t = Transform::new(Builtin::DisplayP3.profile(), &p, Intent::RelativeColorimetric, true).unwrap();
            let build = start.elapsed().as_secs_f64();
            let mut state = 0x49574f52_u32;
            let mut random = || {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state
            };
            let mut times = Vec::new();
            let checksum: u64;
            if kind.ends_with('8') {
                let input: Vec<u8> = (0..PIXELS * 3).map(|i| if kind == "repeating8" { ((i * 37 + i / 13) % 256) as u8 } else { random() as u8 }).collect();
                let mut out = vec![0_u8; PIXELS * 4];
                for _ in 0..4 {
                    let start = Instant::now();
                    t.convert_u8(black_box(&input), 3, black_box(&mut out), 4, false);
                    times.push(start.elapsed().as_secs_f64());
                }
                checksum = out.iter().map(|v| u64::from(*v)).sum();
            } else if kind == "random16" {
                let input: Vec<u16> = (0..PIXELS * 3).map(|_| random() as u16).collect();
                let mut out = vec![0_u16; PIXELS * 4];
                for _ in 0..4 {
                    let start = Instant::now();
                    t.convert_u16(black_box(&input), 3, black_box(&mut out), 4, false);
                    times.push(start.elapsed().as_secs_f64());
                }
                checksum = out.iter().map(|v| u64::from(*v)).sum();
            } else {
                let input: Vec<f32> = (0..PIXELS * 3)
                    .map(|_| match kind {
                        "from8-f32" => (random() & 255) as f32 / 255.0,
                        "float24" => (random() & 0xffffff) as f32 / 16777215.0,
                        "hdr32" => (random() & 0xffffff) as f32 / 16777215.0 * 1.5 - 0.25,
                        _ => (random() & 65535) as f32 / 65535.0,
                    })
                    .collect();
                let mut out = vec![0_f32; PIXELS * 4];
                for _ in 0..4 {
                    let start = Instant::now();
                    t.convert_f32(black_box(&input), 3, black_box(&mut out), 4, false);
                    times.push(start.elapsed().as_secs_f64());
                }
                checksum = out.iter().map(|v| u64::from(v.to_bits())).sum();
            }
            println!(
                "{{\"version\":\"{label}\",\"destination\":\"{destination}\",\"kind\":\"{kind}\",\"pixels\":{PIXELS},\"build_seconds\":{build},\"convert_seconds\":{times:?},\"checksum\":{checksum}}}"
            );
        }
    }
}
