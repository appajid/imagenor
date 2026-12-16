use super::tests::*;
use super::*;
/// A fresh temporary folder for a test's files.
#[cfg(not(target_arch = "wasm32"))]
fn temp_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("imagenor-photomerge-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn photomerge_rejects_insufficient_memory_budget() {
    let (sw, sh) = (520, 220);
    let sc = scene(sw, sh, 5);
    let mut s = Session::new();
    for (k, x0) in [0usize, 180].into_iter().enumerate() {
        s.add_document(doc_from(&format!("img{k}"), &crop(&sc, sw, x0, 10, 260, 200, 1.0), 260, 200, SampleType::U8), None);
    }
    assert_eq!(s.documents().len(), 2);
    // Budget of 1024 bytes is insufficient for the panorama.
    let err = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition", "memoryBudget": 1024})).unwrap_err();
    assert!(err.to_string().contains("not enough memory for file.automate.photomerge"), "{err}");
    assert!(err.to_string().contains("exceeds the"), "{err}");
    // Session state and documents must remain intact.
    assert_eq!(s.documents().len(), 2);
    assert_eq!(s.active().unwrap().doc.name, "img1");
}

#[test]
fn photomerge_estimate_is_the_largest_phase_not_the_sum() {
    // Two 100×100 RGB8 images (4 bytes per pixel in the canvas) on a 150×100 canvas.
    let sizes = [(100, 100), (100, 100)];
    let (cw, ch, cc, bpp) = (150, 100, 3, 4);
    let band = panorama::band_bytes_bound(100, 100, cc, panorama::blend_levels(cw, ch).min(7), cw, ch);
    assert_eq!(band, 150 * 100 * 4 * 12);
    let (rois, accumulators) = (20_000 * 20, 15_000 * 21);
    let (peak, fixed) = estimate_photomerge_memory(&sizes, &sizes, cw, ch, cc, bpp, true, false);
    assert_eq!(fixed, rois + accumulators);
    // The bands phase (ROIs, accumulators and one band) is the largest here.
    let bands = rois + accumulators + band;
    let collapse = rois + accumulators + 15_000 * 12;
    let output = rois + 15_000 * 16 + 15_000 * 4 + 20_000 * 5;
    assert!(bands > collapse && bands > output);
    assert_eq!(peak, bands);
    // A sum of every buffer would be far more.
    assert!(peak < rois + accumulators + 15_000 * 16 + 20_000 * 5 + band);
    // Filling adds its own phase, which does not exceed the bands here.
    let (with_fill, _) = estimate_photomerge_memory(&sizes, &sizes, cw, ch, cc, bpp, true, true);
    assert_eq!(with_fill, (20_000 * 5 + 15_000 * 4 + 15_000 * 4 + (24 << 20)).max(peak));
    // Without blending only the sources and warped layers are held.
    assert_eq!(estimate_photomerge_memory(&sizes, &sizes, cw, ch, cc, bpp, false, false), (80_000 + 80_000, 0));
}

#[test]
fn photomerge_estimate_fits_six_large_photos_in_eight_gib() {
    let photos = [(6000, 4000); 6];
    let (peak, fixed) = estimate_photomerge_memory(&photos, &photos, 27_000, 4_112, 3, 4, true, false);
    assert!(peak < 8 << 30, "{} MiB", peak >> 20);
    assert!(fixed < peak);
}

/// A flat opaque RGBA8 surface covering `area`.
fn flat_surface(area: Rect, v: f32) -> Surface {
    let fmt = PixelFormat::RGBA8;
    let n = (area.width() * area.height()) as usize;
    let data: Vec<f32> = (0..n).flat_map(|_| [v, v, v, 1.0]).collect();
    let mut s = Surface::new(fmt);
    s.write_region(area, &data);
    s
}

#[test]
fn seam_blend_rejects_a_band_larger_than_its_budget() {
    let (a, b) = (Rect::new(0, 0, 64, 64), Rect::new(32, 0, 96, 64));
    let warped = vec![flat_surface(a, 0.3), flat_surface(b, 0.6)];
    let opt = BlendOptions { seamless: true, gains: true, geometry: None, budget: Some(1000) };
    let err = seam_blend(warped, Rect::new(0, 0, 96, 64), &[0, 1], opt, None).err().expect("a 1000 byte budget can't hold a band");
    assert!(err.to_string().contains("not enough memory to allocate"), "{err}");
    // Without a budget the same blend succeeds.
    let warped = vec![flat_surface(a, 0.3), flat_surface(b, 0.6)];
    let opt = BlendOptions { seamless: true, gains: true, geometry: None, budget: None };
    assert!(seam_blend(warped, Rect::new(0, 0, 96, 64), &[0, 1], opt, None).is_ok());
}

#[test]
fn photomerge_succeeds_with_a_large_enough_memory_budget() {
    let (sw, sh) = (520, 220);
    let sc = scene(sw, sh, 5);
    let mut s = Session::new();
    for (k, x0) in [0usize, 180].into_iter().enumerate() {
        s.add_document(doc_from(&format!("img{k}"), &crop(&sc, sw, x0, 10, 260, 200, 1.0), 260, 200, SampleType::U8), None);
    }
    let r = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition", "memoryBudget": 1u64 << 30})).unwrap();
    assert_eq!(r["layers"], 2, "{r}");
    assert_eq!(s.documents().len(), 3);
}

#[test]
fn photomerge_memory_budget_precedence_and_defaults() {
    // The param wins over the environment and the machine.
    assert_eq!(budget_from(Some(123), Some("64"), Some(64 << 30)), 123);
    // Then the environment variable (MiB).
    assert_eq!(budget_from(None, Some(" 64 "), Some(64 << 30)), 64 << 20);
    // An unparsable variable falls through to the machine.
    assert_eq!(budget_from(None, Some("lots"), Some(8 << 30)), 4 << 30);
    // Half of RAM with no upper ceiling.
    assert_eq!(budget_from(None, None, Some(64 << 30)), 32 << 30);
    // At least 1 GiB, and 4 GiB of RAM assumed when unknown.
    assert_eq!(budget_from(None, None, Some(1 << 30)), 1 << 30);
    assert_eq!(budget_from(None, None, None), 2 << 30);
    // Huge values saturate instead of panicking or truncating.
    assert_eq!(budget_from(Some(u64::MAX), None, None), usize::try_from(u64::MAX).unwrap_or(usize::MAX));
    let _ = budget_from(None, Some("18446744073709551615"), None);
    let _ = budget_from(None, None, Some(u64::MAX));
}

#[test]
fn photomerge_rejects_oversized_sparse_source_before_flattening() {
    let mut s = Session::new();
    s.add_document(Document::new("sparse", Size::new(100_000, 100_000), ColorMode::Rgb, SampleType::U8), None);
    let err = load_sources(&s, &json!({"useOpenDocuments": true}), "file.automate.photomerge", None).err().expect("oversized canvas must be refused");
    assert!(err.to_string().contains("too large to flatten"), "{err}");
    assert_eq!(s.documents().len(), 1);
    assert_eq!(s.active().unwrap().doc.name, "sparse");
}

#[test]
fn photomerge_source_load_charges_the_document_and_both_flatten_surfaces() {
    let cmd = "file.automate.photomerge";
    let px = scene(260, 200, 3);
    let one = doc_from("a", &px, 260, 200, SampleType::U8);
    let bpp = one.pixel_format().bytes_per_pixel();
    let output = surface_bytes(260, 200, bpp);
    let cost = SourceLoad::new(None).needed(&one, bpp, 0);
    assert_eq!(document_pixels(&one), output, "a covered 260×200 surface is two 256 px tiles");
    assert_eq!(cost, 3 * output, "the document, the kept surface and the flatten's working surface");

    let mut load = SourceLoad::new(Some(cost));
    assert!(load.admit(cmd, &one, bpp, 0).is_ok(), "the first source fits exactly");
    assert_eq!(load.retained, output);
    let err = load.admit(cmd, &one, bpp, 0).expect_err("the second source exceeds the budget");
    assert!(err.to_string().contains("not enough memory for file.automate.photomerge"), "{err}");
    assert!(err.to_string().contains("260×200"), "{err}");
    assert!(err.to_string().contains("exceeds the"), "{err}");
    assert_eq!(load.retained, output, "a refused source is not counted as retained");

    // An encoded file's bytes are held during the import as well.
    assert!(SourceLoad::new(Some(cost + 99)).admit(cmd, &one, bpp, 100).is_err());
    assert!(SourceLoad::new(Some(cost + 100)).admit(cmd, &one, bpp, 100).is_ok());

    // Every layer of the decoded document is charged, not just the two output surfaces.
    let mut layered = one.clone();
    layered.layers.extend(doc_from("b", &px, 260, 200, SampleType::U8).layers);
    assert_eq!(document_pixels(&layered), 2 * output);
    assert!(SourceLoad::new(Some(cost + output - 1)).admit(cmd, &layered, bpp, 0).is_err());
    assert!(SourceLoad::new(Some(cost + output)).admit(cmd, &layered, bpp, 0).is_ok());

    // Hostile sizes saturate and fail a finite budget instead of wrapping under it.
    assert!(SourceLoad::new(Some(1 << 40)).admit(cmd, &one, usize::MAX, usize::MAX).is_err());
    // Without a budget (Merge to HDR Pro) nothing is assessed.
    assert!(SourceLoad::new(None).admit(cmd, &one, usize::MAX, usize::MAX).is_ok());
}

#[test]
fn photomerge_rejects_over_budget_sources_before_flattening() {
    let (sw, sh) = (520, 220);
    let sc = scene(sw, sh, 9);
    let mut s = Session::new();
    for (k, x0) in [0usize, 180].into_iter().enumerate() {
        s.add_document(doc_from(&format!("img{k}"), &crop(&sc, sw, x0, 10, 260, 200, 1.0), 260, 200, SampleType::U8), None);
    }
    // Enough for the first source, but not for a second one after its own surface is kept.
    let one = &s.documents()[0].doc;
    let bpp = one.pixel_format().bytes_per_pixel();
    let cost = SourceLoad::new(None).needed(one, bpp, 0);
    let budget = cost + surface_bytes(260, 200, bpp) / 2;
    let err = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition", "memoryBudget": budget as u64})).unwrap_err();
    assert!(err.to_string().contains("not enough memory for file.automate.photomerge"), "{err}");
    assert!(err.to_string().contains("exceeds the"), "{err}");
    // Refused during loading, before alignment, warping or a new document.
    assert_eq!(s.documents().len(), 2);
    assert_eq!(s.active().unwrap().doc.name, "img1");
}

#[test]
fn photomerge_rejects_a_panorama_over_budget_after_loading() {
    let (sw, sh) = (520, 220);
    let sc = scene(sw, sh, 5);
    let mut s = Session::new();
    for (k, x0) in [0usize, 180].into_iter().enumerate() {
        s.add_document(doc_from(&format!("img{k}"), &crop(&sc, sw, x0, 10, 260, 200, 1.0), 260, 200, SampleType::U8), None);
    }
    // Enough to load both sources, but below the warp/blend estimate, so the post-alignment
    // check refuses the job rather than the loader.
    let one = &s.documents()[0].doc;
    let bpp = one.pixel_format().bytes_per_pixel();
    let budget = SourceLoad::new(None).needed(one, bpp, 0) + surface_bytes(260, 200, bpp);
    let err = s.execute("file.automate.photomerge", json!({"useOpenDocuments": true, "layout": "reposition", "memoryBudget": budget as u64})).unwrap_err();
    assert!(err.to_string().contains("estimated memory"), "{err}");
    assert!(err.to_string().contains("exceeds budget"), "{err}");
    assert_eq!(s.documents().len(), 2);
    assert_eq!(s.active().unwrap().doc.name, "img1");
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn photomerge_refuses_an_oversized_file_before_reading_or_decoding_it() {
    let cmd = "file.automate.photomerge";
    let dir = temp_dir("oversized-file");
    let path = dir.join("big.png");
    // Not a valid image: reaching the decoder would report a format error instead.
    std::fs::write(&path, vec![0xAB; 4096]).unwrap();
    let err = load_sources(&Session::new(), &json!({"paths": [path.to_string_lossy()]}), cmd, Some(1024))
        .err()
        .expect("a file larger than the budget must be refused");
    assert!(err.to_string().contains("was not read"), "{err}");
    assert!(err.to_string().contains("only 1 KiB is left"), "{err}");
    assert!(!err.to_string().contains("unrecognized"), "{err}");
    assert!(!err.to_string().contains("image format"), "{err}");
}

/// A source that cannot be opened is a file error under a budget too, not a memory error.
#[test]
#[cfg(not(target_arch = "wasm32"))]
fn photomerge_reports_a_missing_file_as_a_file_error_under_a_budget() {
    let cmd = "file.automate.photomerge";
    let missing = temp_dir("missing-file").join("does-not-exist.png");
    let err = load_sources(&Session::new(), &json!({"paths": [missing.to_string_lossy()]}), cmd, Some(1 << 30)).err().expect("a missing file must fail");
    let message = err.to_string();
    assert!(!message.contains("not enough memory"), "{message}");
    assert!(message.contains("does-not-exist.png"), "{message}");
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn photomerge_file_source_is_charged_beside_the_sources_already_loaded() {
    let cmd = "file.automate.photomerge";
    let px = scene(260, 200, 4);
    let open = doc_from("open", &px, 260, 200, SampleType::U8);
    let bpp = open.pixel_format().bytes_per_pixel();
    let cost = SourceLoad::new(None).needed(&open, bpp, 0);
    let png = imagenor_io::export(&open, "source.png", &Default::default()).unwrap().bytes;
    let dir = temp_dir("file-budget");
    let path = dir.join("source.png");
    std::fs::write(&path, &png).unwrap();
    // Exactly enough for the file's encoded bytes, its document and its flatten surfaces, plus
    // two bytes: alone it loads, but not beside an open source that keeps its surface.
    let opts = imagenor_io::ImportOptions { flat_max_pixel_bytes: (cost / 3) as u64, ..Default::default() };
    let pixel_cost = match imagenor_io::import_with_options("source.png", &png, &opts) {
        Err(imagenor_io::IoError::PixelBudget { required, .. }) => usize::try_from(required).unwrap().max(cost),
        Ok(_) => cost,
        Err(e) => panic!("unexpected source preflight error: {e}"),
    };
    let budget = pixel_cost + png.len() + 2;

    let alone = Session::new();
    let (loaded, _, _) = load_sources(&alone, &json!({"paths": [path.to_string_lossy()]}), cmd, Some(budget)).expect("the file alone fits");
    assert_eq!(loaded.len(), 1);

    let mut s = Session::new();
    s.add_document(open, None);
    let err = load_sources(&s, &json!({"useOpenDocuments": true, "paths": [path.to_string_lossy()]}), cmd, Some(budget))
        .err()
        .expect("the retained open source leaves no room for the file's own pixels");
    let message = err.to_string();
    assert!(message.contains("exceeds the") || message.contains("limit exceeded"), "{message}");
    assert_eq!(s.documents().len(), 1);
}

#[test]
fn merge_to_hdr_pro_accepts_sources_without_the_photomerge_budget() {
    let (sw, sh) = (120, 90);
    let sc = scene(sw, sh, 11);
    let mut s = Session::new();
    for k in 0..2 {
        s.add_document(doc_from(&format!("exp{k}"), &crop(&sc, sw, 0, 0, sw, sh, 1.0 + k as f32), sw, sh, SampleType::U8), None);
    }
    // A 1-byte Photomerge budget refuses the sources; Merge to HDR Pro passes no budget and
    // still loads them, so its behaviour is unchanged.
    assert!(load_sources(&s, &json!({"useOpenDocuments": true}), "file.automate.photomerge", Some(1)).is_err());
    let (srcs, fmt, _) = load_sources(&s, &json!({"useOpenDocuments": true}), "file.automate.mergeToHdrPro", None).unwrap();
    assert_eq!(srcs.len(), 2);
    assert_eq!(fmt, PixelFormat::RGBA8);
}
