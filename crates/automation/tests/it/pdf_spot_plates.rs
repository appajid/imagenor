//! Headless save and typed MCP schema agree on PDF spot-plate control.
use imagenor_automation::Headless;
use serde_json::json;

#[test]
fn headless_pdf_save_obeys_plate_options_and_keeps_existing_files_on_bad_params() {
    let mut h = Headless::trusted_local();
    h.handle("doc.new", json!({"width":4,"height":2,"background":"white"})).unwrap();
    h.session
        .edit("Ink", |d, _| {
            let mut surface = imagenor_doc::Surface::new(imagenor_doc::PixelFormat::GRAY8);
            surface.fill_rect(d.bounds(), &[0.5]);
            let mut ink = imagenor_doc::AlphaChannel::new("Print Ink", surface);
            ink.spot = Some((imagenor_doc::Color::rgb(0.2, 0.6, 0.8), 0.5));
            d.channels.push(ink);
            Ok(())
        })
        .unwrap();
    let dir = std::env::temp_dir().join(format!(
        "ignr-pdf-rpc-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for (i, value) in [json!(true), json!(false), serde_json::Value::Null].into_iter().enumerate() {
        let path = dir.join(format!("{i}.pdf"));
        h.handle("doc.save", json!({"path":path,"pdfSpotPlates":value})).unwrap();
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(bytes.windows(11).any(|w| w == b"/Separation"), value != json!(false));
    }
    let path = dir.join("keep.pdf");
    std::fs::write(&path, b"keep").unwrap();
    for value in [json!(0), json!("false"), json!([])] {
        assert!(h.handle("doc.save", json!({"path":path,"pdfSpotPlates":value})).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"keep");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mcp_pdf_plate_schema_accepts_only_optional_booleans() {
    use imagenor_automation::server::SaveParams;
    for value in [json!(true), json!(false), serde_json::Value::Null] {
        let parsed: SaveParams = serde_json::from_value(json!({"pdfSpotPlates":value})).unwrap();
        assert_eq!(parsed.pdf_spot_plates, value.as_bool());
    }
    for value in [json!("true"), json!(1), json!([])] {
        assert!(serde_json::from_value::<SaveParams>(json!({"pdfSpotPlates":value})).is_err());
    }
}
