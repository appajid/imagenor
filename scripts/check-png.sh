#!/usr/bin/env bash
# Rust 1.99/aarch64: opt-level=0 harnesses + cross-crate ThinLTO can miscompile
# fdeflate (wrong pixels, lost ICC or panic). Keep harnesses at opt-level=1.
# Normal release codecs/dependencies remain at opt-level=3. See development.md.
set -euo pipefail
cd "$(dirname "$0")/.."
build=(--offline --release --target "${CARGO_BUILD_TARGET:-$(rustc -vV | sed -n 's/^host: //p')}"
    --config profile.release.package.imagenor-engine.opt-level=1
    --config profile.release.package.imagenor-engine.codegen-units=16
    --config profile.release.package.imagenor-ui-egui.opt-level=1
    --config profile.release.package.imagenor-ui-egui.codegen-units=16)
cargo test "${build[@]}" -p imagenor-codecs --lib --test it
cargo test "${build[@]}" -p imagenor-io --test it png
cargo test "${build[@]}" -p imagenor-engine --lib web_cmds::tests -- --test-threads=1
for filter in quick_export_color_tests quick_png_phys_tests png_embed_icc_tests working_layers_icc_tests; do
    cargo test "${build[@]}" -p imagenor-engine --lib "$filter" -- --test-threads=1
done
cargo test "${build[@]}" -p imagenor-ui-egui --lib export_working_profile_tests -- --test-threads=1
