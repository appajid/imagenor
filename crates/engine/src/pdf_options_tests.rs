use crate::file_cmds::*;
use crate::*;
fn tmp(name: &str) -> String {
    let p = std::env::temp_dir().join(format!("imagenor-pdfx-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    p.to_string_lossy().into_owned()
}
fn join(a: &str, b: &str) -> String {
    std::path::Path::new(a).join(b).to_string_lossy().into_owned()
}
fn session(w: u32, h: u32, _depth: u8) -> Session {
    let mut s = Session::new();
    s.add_document(imagenor_doc::Document::new("Print", imagenor_geom::Size::new(w, h), imagenor_color::ColorMode::Rgb, imagenor_color::SampleType::U8), None);
    s
}

use serde_json::json;

/// `file.saveACopy` writes PDF/X-1a:2001 when its params ask: the output profile by path, the
/// bleed as the trim box, RGB converted to device CMYK; a v4 profile and bad params are refused
/// and write nothing.
#[test]
fn save_a_copy_writes_pdf_x1a_from_its_params() {
    let dir = tmp("pdfx");
    let mut v2 = imagenor_cms::Builtin::CoatedCmyk.profile().to_bytes().to_vec();
    v2[8] = 2;
    v2[9] = 0x10;
    let icc = join(&dir, "v2.icc");
    std::fs::write(&icc, v2).unwrap();
    let mut s = session(300, 150, 8);
    s.edit("resolution", |doc, _| {
        doc.resolution_dpi = 300.0;
        Ok(())
    })
    .unwrap();
    let out = join(&dir, "print.pdf");
    s.execute("file.saveACopy", json!({"path": out, "pdfStandard": "x1a2001", "pdfOutputProfile": icc, "pdfBleedMm": 3})).unwrap();
    let pdf = std::fs::read(&out).unwrap();
    let has = |n: &str| pdf.windows(n.len()).any(|w| w == n.as_bytes());
    assert!(pdf.starts_with(b"%PDF-1.3"));
    assert!(has("/GTS_PDFXConformance (PDF/X-1a:2001)") && has("/S /GTS_PDFX"));
    assert!(has("/TrimBox [8.50 8.50 63.50 27.50]"), "3 mm in from a 1 × 0.5 in page");
    assert!(has("/ColorSpace /DeviceCMYK") && !has("/DeviceRGB"));

    let plain = join(&dir, "plain.pdf");
    s.execute("file.saveACopy", json!({"path": plain, "pdfStandard": "none"})).unwrap();
    assert!(std::fs::read(&plain).unwrap().starts_with(b"%PDF-1.4"), "a plain PDF as before");

    let refused = join(&dir, "refused.pdf");
    for p in [
        json!({"path": refused, "pdfStandard": "x1a2001", "pdfOutputProfile": "coated-cmyk"}),
        json!({"path": refused, "pdfStandard": "x4"}),
        json!({"path": refused, "pdfBleedMm": 3}),
        json!({"path": refused, "pdfStandard": "x1a2001", "pdfBleedMm": 99}),
        json!({"path": refused, "pdfStandard": "x1a2001", "pdfOutputProfile": 7}),
    ] {
        assert!(s.execute("file.saveACopy", p.clone()).is_err(), "{p}");
    }
    assert!(std::fs::metadata(&refused).is_err(), "nothing written");
}

#[test]
fn identical_profile_descriptions_do_not_skip_a_real_cmyk_conversion() {
    use imagenor_cms::{
        Builtin, Intent,
        synth::{CmykParams, cmyk_profile},
    };
    let original = Builtin::CoatedCmyk.profile();
    let dest = cmyk_profile(&CmykParams { tvi: [0.28; 4], grid_a2b: 3, grid_b2a: 3, ..Default::default() });
    assert_eq!(original.description, dest.description);
    assert_ne!(original.to_bytes(), dest.to_bytes());
    let mut doc = imagenor_doc::Document::new("Ink", imagenor_geom::Size::new(1, 1), imagenor_color::ColorMode::Cmyk, imagenor_color::SampleType::U8);
    doc.icc_profile = Some(original.to_bytes());
    let converted = pdf_x1a_options(&doc, &dest, Intent::RelativeColorimetric, true, 0.0).x1a.unwrap();
    assert_eq!(converted.source, Some(original.to_bytes()));
    let kept = pdf_x1a_options(&doc, original, Intent::RelativeColorimetric, true, 0.0).x1a.unwrap();
    assert!(kept.source.is_none());
}

#[test]
fn pdf_profile_resolution_keeps_the_sessions_existing_file_authority() {
    fn gate(_id: &str, p: &serde_json::Value) -> crate::Result<()> {
        if p["profile"] == "coated-cmyk" { Ok(()) } else { Err(crate::EngineError::Other("profile source denied".into())) }
    }
    let mut s = Session::new();
    s.authorize = Some(gate);
    for profile in [None, Some("/outside/printer.icc"), Some("working-cmyk")] {
        let p = PdfParams { profile: profile.map(str::to_owned), bleed_mm: 0.0 };
        assert!(PdfRequest::resolve_for_session(&s, &p).unwrap_err().to_string().contains("profile source denied"));
    }
    assert!(PdfRequest::resolve_for_session(&s, &PdfParams { profile: Some("coated-cmyk".into()), bleed_mm: 0.0 }).is_ok());
    assert!(
        PdfRequest::resolve_for_session(&Session::new(), &PdfParams { profile: None, bleed_mm: 0.0 }).is_ok(),
        "authority restored after the scoped operation"
    );
}
