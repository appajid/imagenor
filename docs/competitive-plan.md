# Competing with Photoshop: Imagenor execution list

Last reviewed/updated: 2026-12-12. Status: active local work. Owner: Appaji Ambarisha.

Success means reliable completion of real image-editing workflows, with strong Indian-language document editing and direct agent automation. Menu count and inherited parity percentages do not establish competitiveness. UI remains English-only. Use public specifications/documentation and original synthetic fixtures; never run or inspect Adobe software. No upload or publication without an explicit owner request.

## Ranked work and acceptance gates

| Rank / task | Work | Acceptance evidence | Current state |
|---|---|---|---|
| 1 / COMP-1 | Establish a trustworthy build/test baseline | Fix the macOS FIFO-test compile failure, rebuild renamed example fixtures, check all workspace targets; run required CI and record any remaining failures without hiding them | All targets compile; FIFO/ABI/native menu checks pass; parser stack overflow fixed; full CI blocked by additional test failures |
| 2 / COMP-2 | Protect native `.ignr` documents | Actual editable Indian-script text layers, styling, paragraph direction and transforms survive export/reopen/re-save; malformed/truncated inputs fail safely; atomic save, recovery and undo tests remain green | Two persistence regressions pass across 15 language samples; broader recovery/IME acceptance remains open |
| 3 / COMP-3 | Complete Indian-language typography | Script matrix for Devanagari, Bengali/Assamese, Gurmukhi, Gujarati, Odia, Tamil, Telugu, Kannada, Malayalam and Urdu/Sindhi; conjunct/matra shaping, IME composition, caret navigation, deletion, selection, copy/paste and save/reopen. Explicitly assess additional scripts such as Meetei Mayek and Ol Chiki; do not equate shared-script coverage with complete language support. Mark installed-font, synthetic, native-IME and web evidence separately | Font/shaping tests exist; interactive coverage incomplete |
| 4 / COMP-4 | Stabilize core editing workflows | Repeatable photo correction, cut-out, composite, painting and Indian-language poster workflows complete with undo/redo, cancellation and save/export; cover failed commands without losing document state | Audit and fix the first failing workflow |
| 5 / COMP-5 | Make PSD/PSB interchange trustworthy | Synthetic and permitted independently sourced fixtures preserve supported layers, masks, type, profiles and smart objects; explicit warnings for unsupported data; independently generated structure checks, no Adobe-runtime oracle | Known major gap |
| 6 / COMP-6 | Make interaction responsive | New idle-machine baseline for brush latency, pan/zoom, transforms, layer updates, large files and cancellation; meet documented per-scenario budgets and guard regressions. No Photoshop speed claim without comparable permitted evidence | Inherited measurements are stale/noisy |
| 7 / COMP-7 | Deepen painting, masking and retouching | Usable pressure/smoothing, clean mask edges, dependable healing/clone/content-aware operations, interactive transform/warp handles and predictable previews | Partial implementations exist |
| 8 / COMP-8 | Professional colour, raw and output | Test high-bit-depth/CMYK/Lab/ICC paths, soft proof, camera-raw support, ordinary export fidelity and print behavior; document each format's direction and limitations | Partial; prioritize common workflows |
| 9 / COMP-9 | Finish workspace, accessibility and hardware | Remove ineffective preferences; keyboard-accessible dialogs, useful error messages, panel persistence, scaling, tablet pressure/tilt and monitor handling verified on actual targets | Open |
| 10 / COMP-10 | Reliable automation and extension points | CLI/MCP/control workflows match GUI semantics, actions replay across documents, cancellation/errors are safe, filter plug-ins stay sandboxed; do not claim Photoshop plug-in compatibility | Strong foundation; incomplete coverage |
| 11 / COMP-11 | Produce installable, tested local builds | Local macOS app first, then actual Windows/Linux and browser validation; clean-machine opening/saving, `.ignr` associations, fonts and recovery. Publication is a separate owner-authorized step | Source/wasm checks exist; packaged validation incomplete |
| 12 / COMP-12 | Add useful optional AI after core reliability | Choose a specific user task, permitted model/licence, local-resource budget and reproducible quality/latency evaluation. Keep core editing functional without AI | Deferred; no provider/model selected |

## Immediate execution tranche

1. Fix the existing Unix FIFO regression test on macOS while retaining its anti-blocking assertion.
2. Rebuild the original Rust example plug-in so its generated fixture matches Imagenor's renamed source and manifest.
3. Add a real `.ignr` editable text-layer persistence matrix, beyond the existing Telugu **layer-name** test.
4. Run targeted regressions and all-target compilation, then the CI gate. Record actual results and next blockers.
5. Advance to IME/caret/selection acceptance after the baseline and persistence contract are established.

## Tracking rules

- A task is complete only when its acceptance evidence passes; preserve failures and skips in the record.
- Update this list, the relevant gap/checklist and local dev log when work lands. Do not inflate inherited overall readiness estimates.
- Commit locally only after required gates pass. Do not combine unrelated feature tasks into a single commit.
- Current evidence lives under ignored `plan/verification/`; references to inherited tests/estimates are labelled as inherited.

## Revision history

- 2026-10-25: created ranked competition plan and began COMP-1/COMP-2. This is an engineering execution list, not a claim of Photoshop equivalence.

## Execution evidence (2026-10-25)

- Fixed the macOS FIFO test without removing its timeout assertion; 17 plug-in ABI tests pass.
- Rebuilt `invert.wasm` from the renamed Rust example and corrected the native AppKit integration assertion for the English-only menu.
- Added actual editable text-layer `.ignr` persistence and edit/re-save tests across 15 Indian-language samples; both pass. Font shaping and IME fidelity are separate acceptance items.
- Full CI exposed a stack overflow in the Affinity tagged-object parser. Replaced recursive object traversal with bounded heap-backed continuations, retaining the existing 384-level limit. All six object encodings accept the boundary and reject excess nesting on a 128 KiB stack; shared class chains/self-references remain intact. 31 active Affinity tests pass, including mutation properties (one child-process helper is intentionally ignored by direct runs).
- Formatting, all-target Clippy, dependency layers and generated scorecard checks passed in the CI attempt. Full CI is not green; no commit or release claim.
- Corrected the renamed description in the project's own synthetic CC0 CMYK profile, preserving all eight other ICC tag payloads byte-for-byte; 33 active CMS integration tests pass (one ignored).
- Corrected the synthetic EXIF fixture's manufacturer length/offset after renaming; its targeted regression passes.
- Open COMP-1 blockers from the wider unoptimized diagnostic run: stack overflows in engine `same_pixels_ignores_the_selection_but_not_layers` and native-format integration tests, plus SVG `a_single_path_clip_becomes_the_groups_vector_mask`. The format failure's unnamed worker still needs isolation. These are observed failures, not yet attributed causes.
- The CMYK effects property test also overflowed; its test strategies are now boxed without changing generated cases. Its targeted 120-case property test passes. This is test-harness work, not evidence of a production renderer fix.

- Current WASM check passes for all 24 wasm-safe crates and the codecs HEIF feature.

## Colour and print priority (owner direction, 2026-10-25)

COMP-8 is now the active feature priority, alongside crash/data-safety blockers. The goal is natural, accurate display and predictable printing, measured against ICC specifications and independent implementations; no promise that arbitrary screens and printers match.

1. **Profile integrity and access:** bundle licensed, unchanged RGB and characterized CMYK profiles; preserve copyright, IDs and all tags; expose explicit assignment/conversion/working-space/proof choices. Never replace a document's existing profile merely because another profile is bundled.
2. **Display accuracy:** verify source → display conversion, near-black gradients, neutral grays, skin-tone patches, alpha and wide-gamut clipping at 8/16/32-bit. Follow the active monitor and surface changes; report sRGB fallback. OS calibration belongs to the monitor path, never the document profile.
3. **Print proofing:** use the actual printer/ink/paper ICC or the print shop's specified exchange condition; validate rendering intents, black-point compensation, paper-white/black simulation and gamut warning. Prevent double colour management in the print path. GRACoL/SWOP characterize specific reference conditions, not every Indian press or desktop printer.
4. **Filter colour fidelity:** audit blur, sharpening, denoise, curves, hue/saturation and colour balance for profile retention, high-bit-depth precision, neutrality, alpha fringes and CMYK black handling; make encoded-versus-linear processing explicit where relevant. Synthetic ramps and colour patches must have numerical assertions before aesthetic comparisons.
5. **Measured print validation:** create original patch charts and record calibrated-display conditions, printer/ink/paper, measurement instrument, reference values and colour differences. Physical print matching remains unverified until measured. No hardware purchase or print job has been authorized or initiated.

First evidence: a mandatory portable CMYK oracle compares 1,649 original ink patches against moxcms across sRGB/Display P3 and relative/perceptual/saturation intents. It passes the existing interpolation budget; maximum differences remain 16/12 eight-bit code values respectively, so this is implementation-agreement evidence, not proof of physical colour accuracy. New downloaded profiles pass parse/byte-retention and all-intent conversion/proof smoke tests; alpha is retained in 8/16/float buffers. 40 CMS unit tests and 35 integration tests pass (one benchmark ignored).

Official sources: https://registry.color.org/rgb-registry/srgbprofiles ; https://registry.color.org/profile-registry/GRACoL2013_CRPC6 ; https://registry.color.org/profile-registry/SWOP2013C3_CRPC5 ; https://www.color.org/displaycalibration/ .

Profile-embedding validation: engine offline resolver/info, New Document mode filtering and Assign Profile mode filtering pass; rendered RGB menu inspected. Strict CMS/engine/UI Clippy, formatting, dependency layers (31 crates), WASM (24 crates plus HEIF codecs) and the full adversarial-command sweep pass. Full workspace CI remains blocked by the previously recorded baseline failures. No commit/upload.

## Named spot colours and Pantone integration — 2026-10-25

Owner requested Pantone support. Official Pantone colour libraries/API embedding requires appropriate software-integration rights; a consumer subscription is not assumed to grant product redistribution rights. Source: https://www.pantone.com/license/software-and-web . No official Pantone colour tables, unofficial scraped copies or Adobe assets were downloaded or bundled.

Implemented the generic authorised-library path: existing ASE spot-swatch imports can feed `channel.newSpot` via `swatch` and optional `group`; the default channel name comes from the swatch. Alternate colours are retained as Lab D50 instead of clipping through an RGB hex preview. RGB/HSB/CMYK/gray alternates convert through the selected working-space ICC profiles. Unknown/non-spot/unevaluable book entries and conflicting explicit colours return errors without document edits. New Spot Channel offers a selector when the library contains spot swatches. `.ignr` retains the ink and name at 8/16/32-bit and creation remains undoable.

Open: official Pantone licence/API agreement and permitted delivery format, library provenance/version metadata, tint/overprint and measured print validation, and measured interchange with external consumers. Lab spot alternates now survive synthetic PSD/PSB export/import within the public format’s 0.01-unit encoding precision (2026-10-25). Individual unhalftoned spot-coverage TIFF plate export is now available (2026-10-31); combined process/spot print separation workflows remain unfinished. This is authorised ASE spot-library support, not certified/full Pantone integration. Tests use original synthetic inks only.

Spot-library validation: 3 engine and 11 channel-options dialog tests pass; strict engine/UI Clippy, layers, WASM24+HEIF, formatting and adversarial command sweep (62.98s) pass. Custom and selected-library-ink dialog states were rendered and visually inspected. Full workspace CI remains blocked by existing failures; no commit/upload.

## PSD/PSB Lab spot alternates — 2026-10-25

Fixed the next spot-colour interchange gap: write Lab spot inks as Lab DisplayInfo records and retain them as Lab on import, avoiding an RGB conversion. Other consumers of the shared plain-colour RGB decoder are unchanged. Signed a*/b* components follow the public colour-structure specification, with bounded values for malformed input and explicit handling of non-finite source components. Behaviour reference: https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/ (Color space IDs); no Adobe software, profiles, library colour data or application-generated fixtures used.

Evidence: independent exact-byte record regression (L*62.34, a*85.67, b*−79.12), signed/boundary/non-finite regression, and actual serialized PSD+PSB export/import twice across 24 configurations (RGB/CMYK documents × 8/16/32-bit × opaque/transparent × PSD/PSB). Ink names including Telugu, Lab alternates, solidity and coverage survive. This is a bounded improvement in spot metadata fidelity; it does not implement press separations, overprint or certify Pantone equivalence.

Owner confirmed authorised imports only, with no Pantone software/library licence; official Pantone tables remain unbundled.

Final PSD Lab spot validation (2026-10-25): 16 related unit +25 integration tests pass; strict IO Clippy, formatting/diff, layers31 and WASM24+HEIF pass. Fetched SHA-verified psd-tools corpus at 96eb134c17b2c65edf4c4151c0f00b802ada86c2 (309 files): existing gate passes with 249 reference matches, 56 differences, 4 skips, 0 errors/crashes; 308 export/re-import renders unchanged, 0 changed, 0 invalid tagged blocks. This retains the existing floor, not a readiness-score increase. Evidence: ignored plan/verification/lab-spot-results.json and logs. Full workspace CI retains earlier blockers; no commit/upload.

## Individual spot plate export — 2026-10-31

Added `file.exportSpotPlate` for an explicitly selected spot channel (numeric index or unique name). It returns a base64 16-bit grayscale TIFF, or atomically writes an explicit `.tif`/`.tiff` output in the native engine/CLI. Automation allows the byte-returning form and rejects ambient output paths. This is a CLI/control/MCP foundation; no new graphical export dialog is claimed.

Ink coverage maps to black-is-full-ink and white-is-no-ink. No display/working-space ICC transform is applied, no grayscale ICC profile is assigned, and alternate colour/preview solidity never scale the samples. The TIFF retains document DPI and ASCII JSON metadata containing the original Unicode ink name, alternate colour, preview solidity, polarity and clamped-sample count. Signed/out-of-range float coverage is clamped and reported; NaN/infinite coverage is refused. Duplicate names require an index. Raw samples are capped at 128 MiB; names at 64 KiB; dimensions/DPI are checked before allocation. Export does not mark the document saved or change undo history.

Example:

```sh
imagenor-cli run artwork.ignr --cmd file.exportSpotPlate --params '{"channel":"Brand Ink C","output":"brand-ink.tif"}'
```

Four engine tests cover 8/16/32-bit source precision/polarity, Unicode metadata roundtrip, independence from preview colour/solidity, invalid requests/resource limits, float clamping/NaN and safe native writes. Automation path-restriction regression passes. An original three-tone plate was generated through the CLI and visually checked; macOS sips independently reports 16-bit samples, 300×100 pixels. The sample's default source resolution is 72 dpi; separate tests verify 300 dpi retention.

The downstream RIP must consume the TIFF as raw single-ink coverage, not colour-managed grayscale artwork. `alternateColor` is identification/preview metadata in the native Color representation (Lab D50: L*=c[0]×100, a*=c[1]×255−128, b*=c[2]×255−128), not a physical ink characterization.

Remaining: process CMYK separations, all-plate packages, registration marks, trapping, halftoning, overprint and measured press/RIP validation. This command never spools a printer job and does not claim complete production separations or physical print accuracy. Official Pantone tables remain unbundled; authorised imports only.

Final plate-export checks: 4 engine tests, automation path-policy regression, strict engine/automation Clippy, layering31, WASM24+HEIF, formatting and full adversarial command sweep (69.66s) pass. Evidence and sample: ignored plan/verification/spot-plate-results.json and spot-plate-demo.tif. Full workspace CI is not claimed green; earlier blockers remain. No source uploaded.

## Reviewed upstream backports — 2026-11-11

Searched 95 distinct recent merged PR candidates across ICC, CMYK, filter, crash and print queries, then inspected eight relevant PRs' details (including the unmerged Average-memory follow-up). Selected three small merged fixes whose old behaviour is still present in the local baseline. Ported source and synthetic regressions into Imagenor's pre-reorganisation paths; retained its branding, native extension, local profiles and authorised-imports-only scope. No remote branch was merged wholesale and nothing was uploaded.

| PR | Local action | Evidence / limits |
|---|---|---|
| [#9076](https://github.com/storytold/photocraft/pull/9076) | Applied Average transparency correction | Mean weights selection coverage rather than alpha; hidden RGB contributes; each pixel's alpha stays intact. 8/16/32-bit, asymmetric selection and history regressions pass. Does not add Smart Filter support or bounded large-image processing. |
| [#12260](https://github.com/storytold/photocraft/pull/12260) | Applied Lab/8 Color Replacement correction | Color mode preserves stored lightness and changes a/b; guard tests retain other modes and Lab/16 behaviour. Upstream intentionally restricts this correction to Lab/8. |
| [#12381](https://github.com/storytold/photocraft/pull/12381) | Applied picked-CMYK eraser matching | Foreground protection/background-swatch sampling use valid original ink picks, quantized to stored sample precision. Stale picks/non-CMYK targets retain fallback. Adapted to the older local eraser without importing separate falloff rewrites. |
| [#9077](https://github.com/storytold/photocraft/pull/9077) | Deferred integration | Smart Average changes the shared algorithm/renderer; upstream identifies unresolved large-image memory findings until #9200 accompanies it. |
| [#9200](https://github.com/storytold/photocraft/pull/9200) | Deferred | Not merged at review; stacked algorithm and memory-admission changes need a separate evaluated integration. |
| [#10260](https://github.com/storytold/photocraft/pull/10260) | Queued for careful port | Flat PSD spot/alpha-channel recovery touches seven files and overlaps Imagenor's new Lab alternate preservation. |
| [#10276](https://github.com/storytold/photocraft/pull/10276) | Queued after #10260 | Spot overprint preview spans compositor/UI/cache/thumbnail paths; a 16-file integration requiring preservation of local profiles and plate export. |
| [#10463](https://github.com/storytold/photocraft/pull/10463) | Queued memory work | Seventeen-file Photomerge/algorithm/RAM-detection refactor; evaluate with its prerequisite architecture rather than applying individual fragments. |

Verified source heads and merge SHAs are recorded in ignored plan/verification/upstream-pr-review-2026-11-11.json. Current evidence: paint127 tests pass, Average10 and eraser10 engine tests pass (one unrelated eraser benchmark ignored). No inherited parity scores changed; broader baseline failures remain separately tracked.

Backport batch final checks: 147 paint/related engine tests pass, one benchmark ignored; strict Clippy, layers31, WASM24+HEIF, formatting/diff and adversarial command sweep (65.76s) pass. Full workspace CI has earlier baseline blockers and is not claimed green. Evidence: plan/verification/upstream-pr-review-2026-11-11.json and adjacent logs (local/ignored). No upload or commit.


## Colour backports (2026-12-11)

Locally adapted three merged upstream fixes to Imagenor's pre-reorganisation engine and egui shell:

| Upstream source | Local behaviour |
|---|---|
| [#19405](https://github.com/storytold/photocraft/pull/19405), `83ef8c6fc519f185f60f968e65a9a0adabfd20e5` | Quick Export encodes untagged linear RGB32 JPEGs as sRGB when conversion is enabled, after compositing transparency onto the matte. Includes its earlier PNG transfer prerequisite, absent from this fork. Tagged images and conversion-off retain their existing colour routes. Quick Export uses standard Huffman tables because this fork's pinned JPEG decoder misreads optimized baseline scans, including uniform gray at 4:4:4; quality is unchanged, but files can be larger. |
| [#19079](https://github.com/storytold/photocraft/pull/19079), `dbd5e4eec41837cc5b20d1826356d828ae9693b7` | RGB Info and Color Sampler CMYK percentages use the selected working CMYK profile. Pointer converters and sampler values are cached and refresh after working-profile changes. Other document modes retain the existing conversion route. Uses Imagenor's cached CMS Transform API in place of upstream's newer converter. |
| [#21032](https://github.com/storytold/photocraft/pull/21032), `09233aa1670f79fbf9fdccd5c41c9e36611e4659` | Color Settings and Proof Setup offer Load for ICC/ICM files. Import validates size, supported class/space and usable transforms; stores exact bytes under a safe name in the app's Profiles folder without overwriting; refreshes menus and selects a compatible field. Capability-scoped automation rejects the ambient filesystem write, including base64 imports. |

Profile defaults, bundled profile bytes, authorised spot-library scope and `.ignr` storage remain unchanged. No physical screen-to-print accuracy claim is implied. Validation results are recorded in the local dev log and `plan/verification/upstream-colour-backports-2026-12-11.json`.

Validation: **63 focused tests pass**, strict all-target Clippy (engine/UI/automation/desktop), adversarial command sweep, layers (31 crates), WASM (24 crates plus HEIF), formatting and whitespace checks pass. Both Load dialogs were rendered offscreen and inspected. The wider export suite retains three PNG failures; the same failures reproduce with the unchanged export module (41 pass/3 fail before, 44 pass/3 fail after adding the three regressions). Full workspace CI is not claimed green.


## Five reliability/export backports — 2026-12-12

| Upstream | Local result |
|---|---|
| [#10757](https://github.com/storytold/photocraft/pull/10757) | Motion Blur and Emboss halo arithmetic saturates on extreme float inputs. |
| [#21116](https://github.com/storytold/photocraft/pull/21116) | ICC imports explain successful installation when working-space selection is unavailable. |
| [#20990](https://github.com/storytold/photocraft/pull/20990) | Quick PNG preserves print resolution independently of descriptive metadata choices. |
| [#13916](https://github.com/storytold/photocraft/pull/13916) | PNG-24 respects Embed Color Profile; Quick PNG retains its no-ICC choice. |
| [#17303](https://github.com/storytold/photocraft/pull/17303) | Selected working RGB/Gray profiles describe untagged export copies; existing tags win. Export As, Layers to Files, preserving Save for Web and non-converting Quick WebP covered. Profile reads are gated before floating moves commit. |

The older Layers to Files seam now has explicit ICC option support and a checked Include ICC Profile control. PSD/PSB exports honor the same explicit omission flag. Native `.ignr` documents and profile defaults retain their existing behavior. Picker continuations retain the captured source interpretation; preview caches refresh when working settings change.

**Validation:** 50 focused tests plus 62 IO round trips pass; strict affected-crate/app Clippy, adversarial sweep, layers31 and WASM24+HEIF pass. Final UI/WASM checks cover the checkbox; Export As and Layers to Files were visually inspected. Parity regenerated without menu changes; formatting/whitespace pass.

**Historical verification limitation (corrected below):** that run used an opt-level=0 release harness with ThinLTO and reported PNG decode failures, including Display P3 iCCP. It checked ICC separately with zlib and stripped iCCP only from test decoder input. The subsequent investigation traced those failures to the local build configuration; the old record remains an audit of that run, not the current decoder status. Source heads and original results: `plan/verification/five-upstream-fixes-2026-12-12.json` (local).


## PNG/ICC verification correction — 2026-12-12

The earlier diagnosis of decoder defects was incorrect. An independent fdeflate-only
reproducer reading identical, preverified Python-zlib streams fails with a level-0
harness plus optimized dependencies and ThinLTO on the installed Rust 1.99.0,
Apple silicon toolchain. The same streams decode exactly with a level-1 harness,
normal release optimization, or LTO disabled. Registry source bytes match their
published crate archives; no dependency or production decoder change is needed.

Added `scripts/check-png.sh` using level-1 engine/UI harnesses and normal optimized
release dependencies. Restored the complex 64×48 web fixture, removed the test-only
iCCP stripping, and require complete PNG decoding to agree with an independent
zlib ICC oracle. New IO regressions cover 224 profile/depth/alpha/compression/Adam7
combinations and Display P3 PNG → `.ignr` → PNG preservation at both depths.

The three formerly failing exports and all 46 web tests pass. The script passes
994 tests (897 codec, 37 PNG IO, 54 engine export, 6 UI); the pinned PngSuite test
compares 162 valid images, and all 62 IO round trips pass. Full workspace CI and
physical print matching are outside this result. Final lint/build checks and
reproducer details: `plan/verification/png-decoder-2026-12-12/results.json` (local).


## Next ICC and CMYK backports — 2026-12-12

| Upstream | Local result |
|---|---|
| [#19312](https://github.com/storytold/photocraft/pull/19312), `7056e8ae62340ba15fea25c88d7a989d65f8ce5c` | Artboards to Files can embed the session working RGB/Gray profile on an untagged export copy. Tagged sources win. Include ICC Profile is checked in the dialog; off omits the file tag while retaining source interpretation. Working-profile reads are authorized before floating moves commit. |
| [#16653](https://github.com/storytold/photocraft/pull/16653), `13a3c3acaae86a44ae43cd82833eeddab72fbe52` | Completed the missing mode-specific Layers to Files behavior: untagged CMYK exports use the working CMYK profile when ICC is requested; CMYK PNG exports carry no ICC with that option on. Off retains the source profile for rendering and omits it only from output. Existing PSD/PSB omission and checked Layers control are reused; Indexed output and layered TIFF omission are covered. |
| [#9246](https://github.com/storytold/photocraft/pull/9246), `ed876f35d6defb5fd998e753c5a9b4e26c23c849` | Split Channels uses the native CMYK composite when supported, retaining exact process inks. Ported the missing polarity prerequisite: process channels are grayscale white-paper/dark-ink; Merge CMYK applies the inverse. Extra alpha/spot sample polarity and non-CMYK behavior stay as before; unsupported stacks retain the RGB composite fallback. |

These are adaptations to the older unified engine and its available export formats.
The newer Artboard PNG-8/PNG-24 aliases and advanced export-options dialog are not
introduced. Split/Merge preserves process samples; this change does not add
original-CMYK-profile provenance across the separate grayscale documents.
No bundled profile bytes, defaults, dependencies or `.ignr` schema were changed.
Official Pantone datasets remain unbundled; authorised imports only.

Regression coverage includes RGB/Gray at 8/16-bit, CMYK layer exports at 8/16-bit,
Split/Merge at 8/16/32-bit, exact ICC bytes, embedding choices, source immutability,
Gray-to-RGB WebP interpretation, invalid flags, and denied working-profile reads
with floating selections and zero writes. The Artboards checkbox was rendered
offscreen and visually inspected. Final counts, build checks and the 24 MP read
benchmark are recorded in `plan/verification/icc-cmyk-batch-2026-12-12/results.json`
(local). Full workspace CI and physical print matching are not claimed.

Validation: **9 new regression tests pass** (8 engine, 1 UI), with 1,250 successful test executions across the focused batch, existing command suites, artboard integration, PNG/ICC/UI suite, IO round trips, automation, adversarial sweep and benchmark. This execution count includes overlapping filters. Strict engine/UI/automation Clippy, layers31, WASM24+HEIF, formatting and whitespace checks pass; release parity regeneration changes no menu data. In one 6000×4000 read-path comparison, the old RGB route took 2.05 s and native inks 0.33 s. The benchmark uses release dependencies and the documented level-1 verification harness; it excludes complete Split/Merge and does not establish an application-wide throughput claim. All work remains local.


## ICC depth conversion and CMYK painting — 2026-12-12

| Upstream | Local result |
|---|---|
| [#16571](https://github.com/storytold/photocraft/pull/16571), `e0534fcbcb679cc6e5a794a85a3865604db933aa` | RGB/Gray conversions across 32-bit depth use the document's tone curve and a matching linear ICC profile. Already-linear samples are not decoded twice. Narrowing encodes before quantization and assigns a matching profile. EXR, PNG and BMP regressions verify sample interpretation; P3, per-channel curves, alpha, channels and history covered. |
| [#16533](https://github.com/storytold/photocraft/pull/16533), `7242b84e344e9e598ac156ebdb3a1ed8543b30c1` | Color Replacement tolerance and foreground conversions use the document CMYK profile, including live dabs after construction. CMYK/8 Color blends complemented CMY directly, retaining backdrop K and alpha and honoring picked CMYK inks. Other CMYK depths/modes retain the RGB formula through the correct profile. |
| [#19217](https://github.com/storytold/photocraft/pull/19217), `af919b17384ac46ef909412d9a5d981db40a5306` | Gradient's supported blend modes work on four process inks at 8/16-bit. Source inks are rounded to stored levels for exact Hard Mix ties; non-separable K rules and source-over/locked-alpha behavior are covered. Normal, Dissolve, buckets, masks, other models and 32-bit CMYK retain the earlier route. |

Adapted the newer engine split and FillMode API to this older unified engine and
BlendMode interface. Kept the previous Lab/8 replacement rule and history label.
Tests use original ink patches and the already licensed GRACoL/SWOP profiles; no
FOGRA dataset or application-authored image fixtures were added.

One deliberate safety adaptation: depth conversion now returns an error when a
required RGB ICC transform cannot be constructed, before modifying samples. Its
smart-object caller propagates the error. This avoids assigning a new profile to
fallback samples with a different interpretation. The regression checks both
unchanged pixels/profile and unchanged history on failure.

**15 new regression tests pass.** Full color/paint/algo library and integration
tests pass (830 active tests, with existing ignored benchmarks); affected engine
suites, previous ICC/PNG/UI regressions, 62 IO round trips and automation checks
pass. Strict all-target Clippy, adversarial command sweep, layers31, WASM24+HEIF,
formatting and whitespace checks pass. A single release-mode 6000×4000 CMYK
Multiply gradient run improved from 437.62 ms to 229.93 ms using the same fixture.
This measures the painting call, excluding setup and compilation; the ink values
change as intended, so it is not a bit-identical-output optimization claim.

No dependencies, bundled profile bytes, working-space defaults, `.ignr` schema or
UI layout changed. No publication. Full workspace CI, all ICC profile classes and
physical screen-to-print matching are not claimed. Provenance, exact scope and
validation: `plan/verification/depth-cmyk-paint-2026-12-12/results.json` (local).


## 2026-12-12 — native CMYK previews and Print ICC controls

Locally adapted upstream #9940 (7216959a0a1d24bed3963bfd696229e58c911966)
and #18932 (d1e58965d8fcc8a50e9053921b599acaaf85b385). Partial CMYK channel
views and channel thumbnails read the document's composited inks directly,
retaining rich-black C/M/Y/K identity. Hidden-channel colour views use the
document's CMYK profile. Composite and ink thumbnails share the existing
large-document proxy; RGB/Lab paths and texture caching are preserved.

Print shows the document profile, handling, printer profile, rendering intent
and black-point compensation. Printer-managed controls are disabled, BPC is
visually unchecked without losing its saved setting, and driver reminders
explain which colour management to enable. No Color Management hides ICC
controls. No print-engine or command-parameter change; no physical jobs sent.
All three modes were visually checked with offscreen screenshots.

Five new regressions pass. Compositor390, channel-view19, Print-filter UI13,
real-file IO corpus13, IO roundtrip42 and corpus infrastructure15 pass, with
existing optional tests ignored. Strict compositor/UI/xtask Clippy, layers31,
WASM24+HEIF, formatting and whitespace pass. The broader IO corpus gate still
fails an existing SVG rounded-clip unit test in untouched code (382 passed,
1 failed,2 ignored); real-file integrations were checked separately afterward.
Two external corpus repository URLs were repaired after a fork-branding 404;
pinned upstream commits and checksum manifests are unchanged.

#8222 Channel Mixer and #6787 spot dot gain remain deferred. No dependencies,
profile assets, working-space defaults or native document schema changed in
this batch. Existing World-Ready text work was preserved. No publication and
no claim of full CI or physical colour-match verification. Local provenance,
logs and screenshots: `plan/verification/channel-print-2026-12-12/results.json`.


## 2026-12-12 — SVG clipping regression and full IO corpus gate

Resolved the SVG gate failure reported by the channel/Print batch. Its cause was
a test tied to the old logo's clip-path structure: the current Imagenor icon has
no clip path. Replaced that stale asset assertion with an original transformed
single-child clipping fixture. It checks that group collapse keeps the editable
shape and vector mask, and that inside/outside pixels are clipped correctly.
The existing multi-child resvg pixel oracle and complex-clip fallback checks
remain. Production SVG import code and artwork are unchanged.

The complete `xtask test-corpus -p io -- --test-threads=1` gate passes: **903
passed, zero failed, nine pre-existing ignored, zero filtered out** (383 unit,
2 additional integration, 518 main integration). This includes the psd-tools
mutation sweep; no filters or added skips. All pinned corpora verified against
the existing checksums. SVG-focused14, strict IO all-target Clippy with
corpus+HEIF, WASM24+HEIF, layers31, formatting and whitespace pass.

This clears the prior SVG limitation for the full IO gate. All changes remain
local; no commit or publication. Evidence:
`plan/verification/svg-io-corpus-2026-12-12/results.json`.


## 2026-12-12 — PDF ICC embedding and PSD/TIFF merged transparency

Locally adapted #17242 (f373bcb07b217c51e19e72f74d3b44bf0d0867af) to the
existing single-page PDF writer: Export's profile flag controls ICC attachment,
while the document keeps its profile during compositing. Convenience export
retains embedding by default. Tests cover RGB/Display P3, Gray/sGray and CMYK
at 8/16/32-bit, exact embedded bytes, matching device spaces with embedding off,
identical decoded image samples and unchanged source data. Untagged documents
remain untagged. Multipage/spot-plate PDF support remains separate work.

Backported #8877 (4e8605aea96b005bd35efa1b9746c93b0cce748c): PSD recognises
`MTrn` alongside `Mtrn`, `Mt16` and `Mt32`. High-depth layer blocks follow kept
markers; opaque saves drop stale merged-transparency markers so a user alpha
channel is not consumed on reopen. Synthetic layered TIFF cases cover both
byte orders at 8/16-bit. An additional CMYK regression covers native process
inks, GRACoL ICC bytes, named alpha and spot planes at all depths with compatibility
saving on/off, and verifies that export leaves the source unchanged.

Six new regressions pass. The complete IO/PSD corpus gate passes **1345 tests,
zero failed, nine pre-existing ignored, zero filtered out** (IO908, PSD437),
including malformed-file mutations. Strict all-target IO/PSD Clippy with
corpus+HEIF, WASM24+HEIF, layers31, formatting and whitespace pass. Existing
SVG regression repair and World-Ready text work are preserved. No dependency,
profile-asset, working-default or `.ignr` schema change; no publication or
physical print-matching claim. Local patches, snapshots, scope and logs:
`plan/verification/pdf-icc-psd-alpha-2026-12-12/results.json`.


## 2026-12-12 — working-space interpretation and composite-first sRGB export

Locally adapted #17195 (7c645e5266e36f6a674ca8d28a5c904028e32742) and #14312
(f196cfc0172a1ac016d99f9831672398e41250ea). Untagged RGB/Gray documents use
Color Settings' selected working profile for display, profile/mode conversion,
gamut warnings/selections, layer copying and smart-object destination profiles.
Embedded profiles retain precedence. Canvas and Color Range caches refresh when
the working interpretation changes. Profile Info reports that interpretation
without assigning ICC metadata to the document.

The older unified engine also needed an integration bridge to the prior #16571:
custom untagged working profiles now inform float-depth crossings. Widening
linearises through that space; narrowing a custom encoded float source avoids
a second transfer curve. Existing factory/standalone depth behaviour is retained.
Exact-profile tagging preserves samples, including HDR values. Single-layer
appearance and undo checks accompany the depth bridge.

Eligible original-size RGB/8 Adobe-RGB-compatible web/Quick Export images now
blend before conversion to sRGB. The temporary flattened layer preserves alpha.
Resized exports, other profiles/depths and unsupported layer features retain the
prior route. Untagged web-export fallback policy is unchanged. No PDF, TIFF or
PSD source changes belong to this batch. #10260 remains deferred for coordinated
spot-polarity migration.

**15 new regressions pass; 304 distinct targeted tests pass.** These include the
affected colour/display/selection/copy/smart/web/mode/image suites, previous ICC
and CMYK regressions, Color Range and working-profile export UI checks, and the
adversarial command sweep. Two existing benchmark cases remain ignored. Strict
all-target engine/UI Clippy, WASM24+HEIF, layers31, formatting and whitespace
pass. The final untagged-working canvas screenshot was inspected. Tests use our
own ICC tables and original synthetic samples; the conversion oracle accounts
for ICC fixed-point coefficient serialisation without relaxing sample checks.

No dependency, ICC asset, working-default or `.ignr` schema change; no commit or
publication. Full workspace/engine corpus CI and physical print matching are not
claimed. Evidence and exact limitations:
`plan/verification/working-space-export-2026-12-12/results.json`.


## 2026-12-12 — coordinated PSD spot migration and flattened CMYK channels

Locally adapted the PSD portions of #8885
(996b55eb41e4b4391ac643fdadf515c2101a071d), together with #10260
(96b28979cea9572eba59b1a0d00f705f4fc13357). PSD/PSB saves complement spot
planes into the standard zero=solid-ink convention; alpha and Quick Mask planes
remain straight. One helper handles complete samples at 8/16/32-bit. The native
density convention and `.ignr` schema are unchanged. Known earlier straight-spot
saves retain their ink using the exact legacy metadata rule, and resaves migrate
them to fresh channel identifiers. Retained 1053 resources are not duplicated.

Flattened PSDs now keep their first spot/alpha channel when their complete names
identify the extras. Unicode names take precedence; legacy names decode as
MacRoman without BOM sniffing, with bounded handling of excess/truncated names.
Resource1067 provides unknown DisplayInfo spots with an alternate matched by
channel ID. Lab stays native, preserving out-of-RGB-gamut coordinates. Known
primary colours retain precedence; device CMYK primary/alternate colours use
the document ICC profile, covered with GRACoL and SWOP fixtures.

The TIFF codec stack (#7415/#8878) remains separate. The current TIFF writer
continues to warn and omit extra planes; its wrapper now omits fresh PSD IDs for
those absent planes as well. Historical padded DisplayInfo classification and
ambiguous mixed-polarity old files remain limitations, as documented in the
verification report. No official Pantone assets or additional ICC profiles added.

**24 new regressions pass.** The complete IO/PSD corpus gate passes **1369 tests,
zero failed, nine pre-existing ignored, zero filtered out** (IO928, PSD441).
Every prior passing corpus test remains present. This includes malformed-file
mutations, raw PSD/PSB planes, transparent/opaque RGB/Gray/CMYK/Lab at all depths,
Quick Mask, legacy saves/resaves, exact ICC retention, native Lab alternates,
MacRoman and Indian Unicode names, and malformed metadata. Strict all-target
IO/PSD Clippy, WASM24+HEIF, layers31, formatting and whitespace pass.

PSD now directly uses `encoding_rs = "=0.8.42"` for the format's legacy names.
That exact version already existed in Cargo.lock; all dependency versions and
checksums are unchanged. The missing locked source was fetched through Cargo.
Prior World-Ready lock changes are preserved. No commit or publication, and no
physical print-matching or full-workspace CI claim. Evidence:
`plan/verification/psd-spot-migration-2026-12-12/results.json`.


### Reliability backports — 2026-12-13

Applied upstream #8707 (oversized retouch preflight) and #9324 (one recovery listing per key). The retouch guard rejects excessive input spans before allocating rendered tiles and keeps the exact post-render check; its early estimate is deliberately conservative under brush dynamics. Recovery enumeration now finishes before judging keys, preserves `.ignr`, and rechecks a sidecar around the committed-bundle fallback. Three synthetic paint regressions and three deterministic autosave regressions pass.

Validation: affected paint/native-format suites **301 passed**, zero failed; the complete default pinned corpus (PSD, codecs, IO, engine) **4819 passed**, zero failed, 34 existing opt-in skips. The opt-in adversarial command test also passed. Strict Clippy on all paint/format targets, WASM, layering, formatting and whitespace checks passed. The release benchmark compared identical accepted coverage over 24,046,020 dense pixels: direct-render times [8.667, 6.846, 6.389] ms versus guarded times [9.108, 6.691, 6.156] ms (three single calls; no general speedup claim). Oversized rejection is recorded separately. Evidence: `plan/verification/reliability-backports-2026-12-13/results.json`. No parity score change, new command, commit or publication.

Still open: the renderer has no universal pre-allocation tile ceiling; conservative preflight can reject a dynamically smaller stroke. Broader TIFF extra samples, PDF spot plates and desktop recovery-service runtime checks are separate work.


### TIFF ICC and CMYK extra channels — 2026-12-13

Applied #7415 and the TIFF IO portions of #8878, adapted to the existing #8885/#10260 PSD migration. TIFF codecs and flat/layered IO retain up to 16 spot, alpha and Quick Mask planes; channel names, native Lab alternates, ink polarity and identifiers travel with them. CMYK ink metadata and exported CMYK spot colours use the document ICC profile. TIFF ID lists may omit image transparency; TIFF never invokes the legacy straight-PSD heuristic. Existing PSD file behavior is preserved apart from capping legacy Pascal names at 255 bytes.

Validation: full codec/IO/PSD corpus **2308 passed, zero failed, 14 existing skips**; 28 additional active tests and two updated regressions. The six new ICC/CMYK tests include a 96-case native CMYK/profile/depth/compression/embedding matrix. Strict Clippy, WASM (24 crates plus HEIF), native application/CLI checks, layering, formatting and whitespace checks passed. A reproducible release benchmark round-trips native CMYK, ICC and three extra planes at 24 MP; timings and exact commands are in `plan/verification/tiff-icc-cmyk-2026-12-13/results.json`.

Limits: 16 extra planes; saving with user channels omits image transparency from the TIFF composite (layered data retains layer alpha). Layered Lab, PDF Separation, overprint preview and measured press/RIP fidelity remain open. No readiness score changed, commit or upload.


### PDF named spot plates and ICC metadata — 2026-12-13

Backported the core of #10384 to the local single-page PDF writer. PDF exports retain named spot channels as overprinting Separation images and Multichannel documents as plates alone. Normal alpha/Quick Mask channels are excluded. CMYK alternates use the document profile; native Lab ink metadata avoids an RGB gamut round trip. `pdfSpotPlates` defaults true in IO, shared save commands and headless automation; explicit false disables plates and refuses a Multichannel file with no image to write. The existing print API and ICC-tagging behavior are preserved.

Validation: full IO/PSD corpus **1391 passed**, zero failures; engine file 70, engine print 43, automation 172 and opt-in adversarial command 1 pass. Ten new regression tests. Ghostscript 10.07.1 tiffsep plus Pillow validate seven named plates byte-for-byte, including nonzero process inks unchanged by spot overprinting. Strict Clippy, WASM24+HEIF, native app/CLI compilation, layering and formatting pass. The 24 MP benchmark and full provenance are in `plan/verification/pdf-spot-icc-2026-12-13/results.json`.

Limits: 8-bit plates, 56 ink plates and a 1 GiB retained image/plate budget. Distinct ink names are required; All/None are refused and process colourant names warn. Plain viewers may show the last plate opaque: use overprint preview or a separating RIP. No PDF/X, multipage/vector output, PDF import or physical press-matching claim. The upstream metadata namespace remains unchanged for compatibility; no licence-dependent Pantone library was added. No score increase, commit or publication.


### Priority backlog progress — 2026-12-13

Priority backlog: 20 of 68 upstream entries are now adapted and verified locally. Recovery publication/permissions, PSD text and live shapes, smart-object copy, resampling, JPEG chroma, PNG transparency, Curves tile sharing and GPU effect-map reuse improved. Full engine/UI/GPU suites: 6,581 passed; full IO corpus: 4,866 passed (overlapping suites). The remaining 48 entries and prerequisites are tracked in plan/upstream-pr-inventory-2026-12-13/execution.md. No readiness score or publication changed.


### Crash-safety backports — 2026-12-28

Applied upstream #9398, #9421, #9680 and #10895, each a crash that a malformed file, command parameter or plug-in could trigger. An SVG embedded in an SVG now shares the drawing's 512-level nesting budget. Other XML (OpenRaster, Krita, Camera Raw XMP, keyboard shortcut sets, layer XMP) goes through one depth-checked parser, `crates/io/src/xml.rs`, which also refuses internal DTD subsets where a DTD is allowed; Imagenor's own Camera Raw sidecar updates and PDF metadata merge use it too. A plug-in code section that declares no functions but holds bytes is refused before wasmi divides by the count. Warp mesh edits refuse malformed meshes, a 65th patch and non-finite results, leaving the mesh unchanged; finding a clicked point near the right and bottom edges is also more accurate.

Validation: 30 new regressions. With the guards removed, the 11 file, parameter and plug-in tests that cover them abort or panic; the malformed-mesh split panicked and the 65th split was accepted on the unmodified code. Geometry **53**, plug-ins **34**, IO **940** (**983** with the pinned corpus, dev profile) and engine **2662** passed, zero failed, existing skips unchanged; the opt-in adversarial command test, the UI's transform (**247**) and warp (**42**) tests, WASM (24 crates plus HEIF), layering and formatting passed. One existing PSD test built its oversized mesh with the 65th split that is now refused, so it fits that mesh instead (as upstream does); its assertions are unchanged.

Limits: strict Clippy does not pass on Rust 1.100.1 because of four `needless_range_loop` findings in code this change does not touch (`cms/src/synth.rs`, `raw/src/ljpeg.rs`, `algo/src/puppet.rs`, `engine/src/multichannel_cmds/tests.rs`); the changed files have none. An SVG whose DTD entities hold markup could still hide nesting from the depth check; the next entry closes that. The full workspace CI gate was not run. No score change or publication.


### SVG DTD nesting — 2026-12-29

Applied upstream #9670, the gap the previous entry left. The parser expands a DTD's entities after the nesting check, so an entity holding markup, or a quote in a DTD comment or declaration that made the check skip ahead, could still overflow the stack. The check now walks the DOCTYPE's internal subset and refuses entities that hold markup, in a drawing and in an SVG embedded in one. This also covers an `.ignr` whose embedded SVG source is parsed only on a later resize or PSD save. Namespace and text entities, as drawing apps write them, still open.

Validation: three new regressions; without the change the two crash tests abort with a stack overflow, and the third, which guards ordinary DTDs, passes either way. IO **942** (**985** with the pinned corpus, dev profile) and engine **2663** passed, zero failed, existing skips unchanged; the opt-in adversarial command test, WASM (24 crates plus HEIF), layering and formatting passed. Clippy reports nothing in the changed files; the four findings noted above remain. The full workspace CI gate was not run. No score change or publication.


### Clean full check on Linux — 2026-12-29

The full check stopped at lint on Rust 1.100.1 and had failing tests on Linux. Five `needless_range_loop` findings (CMYK synthesis, lossless JPEG, puppet warp, two tests) are rewritten without changing results. Seven tests are repaired: six UI tests did not clear egui's texture updates, which epaint 0.36.2 turns into a panic, and the Linux file-filter test still expected the pre-rename `.pcraft` pattern. No assertion was removed and no test skipped.

Validation: each step of `cargo xtask ci` passed, run separately: formatting, strict workspace Clippy, layers (31), scorecard, tests (**12202 passed**, zero failed, existing skips unchanged), the adversarial command test, doctests and WASM (24 crates plus HEIF). Tests used plain `cargo test`, with Mesa's software Vulkan driver for the 14 that need a graphics adapter; without one those 14 fail.

Limits: `an_ambient_map_or_lut_never_renders_unfiltered_pixels_into_the_stack_cache` compares a process-wide cache size, so it can fail when tests share a process; it failed once and passed once here. nextest, which CI is set up to prefer, gives each test its own process. The manual GitHub workflow installs neither nextest nor a software Vulkan driver, so it can still fail there. macOS and Windows were not tested. No score change or publication.


### Remaining crash fixes — 2026-12-30

Applied upstream #9405, #9516, #13817, #16966, #25732, #25703, #22564, #10257, #10650 and #11155, the rest of the crash section of the upstream comparison.

- **Files:** a drawing that makes the SVG library panic is an error or a dropped element, not a crash, and so is an icon-theme mask; colour-font glyphs, which upstream #9405 leaves out, have the same guard. PSD adjustment offsets are checked, and a JPEG frame header must be whole and have a size.
- **Memory:** flattening, stamping, merging, copying merged or grouped content, Background From Layer, Match Color, Indexed Color, Bitmap, printing, pattern fills, Rasterize Layer and Rasterize Layer Style refuse a canvas too large for the budget before allocating, and leave the document as it was. Canvas Size extends the largest canvas tile by tile.
- **Commands:** a panic in the checks before a command, or in the bookkeeping after it, no longer closes the app; a committed edit still counts as done and is still journaled. A refused Fill or Indexed Color leaves a floating selection floating.
- **Graphics:** a panic during a canvas upload switches to the CPU canvas, saves unsaved work for recovery and keeps the window open, without offering a retry that would fail the same way. A device that is really lost still saves and closes.
- **Painting:** non-finite brush values and points no longer spoil a stroke, and long strokes no longer hold every step in memory.

Validation: 46 new regressions. With the guards removed 38 of them fail, by panicking, aborting on a multi-gigabyte allocation or running past a minute; the other eight check behaviour that must not change, including that streamed brush steps give the same dabs. Each step of `cargo xtask ci` passed, run separately: formatting, strict workspace Clippy, layers (31), scorecard, tests (**12248 passed**, zero failed, existing skips unchanged), the adversarial command test, doctests and WASM (24 crates plus HEIF). Mesa's software Vulkan driver was used for the tests that need a graphics adapter.

Limits: the graphics panics are injected by tests; no real driver reset was tried. The budgets are fixed sizes (4 to 32 GiB on 64-bit, by operation), not the machine's free memory, so a large canvas under them can still run out on a small machine. Other commands that work on the whole canvas were not audited. Upstream's CMYK-profile change in #25703 is not included. macOS and Windows were not tested. No score change or publication.
