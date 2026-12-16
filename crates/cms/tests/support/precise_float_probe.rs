#![cfg(test)]
use imagenor_cms::{Builtin, Intent, Transform};
use std::{io::Write, path::Path};
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let dir = Path::new(&args[1]);
    std::fs::create_dir_all(dir).unwrap();
    for domain in ["from8", "from16", "float24", "hdr", "mixed8", "mixed16", "neighbor16", "wide-hdr"] {
        let mut state = 0x48545243_u32;
        let mut input = Vec::with_capacity(5_000_000);
        for i in 0..1_000_000 {
            for _ in 0..3 {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                let q16 = (state & 65535) as f32 / 65535.0;
                let high = (state & 0xffffff) as f32 / 16777215.0;
                let v = match domain {
                    "from8" => (state & 255) as f32 / 255.0,
                    "from16" => q16,
                    "float24" => high,
                    "hdr" => high * 1.5 - 0.25,
                    "wide-hdr" => high * 32.0 - 16.0,
                    "mixed8" if i % 5 != 4 => (state & 255) as f32 / 255.0,
                    "mixed16" | "neighbor16" if i % 5 != 4 => q16,
                    "neighbor16" => f32::from_bits(q16.to_bits() + 1),
                    _ => high * 1.5 - 0.25,
                };
                input.push(v);
            }
            input.push(if i % 257 == 0 { f32::from_bits(0x7fc12345) } else { 0.375 });
            input.push(if i % 2 == 0 { -0.0 } else { 0.8125 });
        }
        for name in ["synthetic", "gracol"] {
            let dst = if name == "synthetic" {
                Builtin::CoatedCmyk.profile().clone()
            } else {
                (*imagenor_cms::bundled::find("gracol-2013-crpc6").unwrap().profile().unwrap()).clone()
            };
            let t = Transform::new(Builtin::DisplayP3.profile(), &dst, Intent::RelativeColorimetric, true).unwrap();
            let mut output = vec![0.0; 6_000_000];
            t.convert_f32(&input, 5, &mut output, 6, true);
            let bytes: Vec<u8> = output.iter().flat_map(|v| v.to_le_bytes()).collect();
            std::fs::File::create(dir.join(format!("{domain}-{name}.f32"))).unwrap().write_all(&bytes).unwrap();
        }
    }
}
