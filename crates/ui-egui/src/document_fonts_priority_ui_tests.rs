use crate::{ImagenorApp, Services};
use imagenor_engine::Session;
use serde_json::json;
/// Inter renamed in memory to `family`, so each test has a family nothing else installs.
fn renamed_font(family: &str) -> std::io::Result<Vec<u8>> {
    let mut bytes = imagenor_text::fonts::INTER_REGULAR.to_vec();
    let count = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let record =
        (0..count).map(|i| 12 + i * 16).find(|r| &bytes[*r..*r + 4] == b"name").ok_or_else(|| std::io::Error::other("bundled Inter lacks its name table"))?;
    let ps = family.replace(' ', "");
    let names = [(1u16, family), (2, "Regular"), (6, ps.as_str()), (16, family), (17, "Regular")];
    let mut table: Vec<u8> = [0u16, names.len() as u16, (6 + names.len() * 12) as u16].iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut strings = Vec::new();
    for (id, value) in names {
        let encoded: Vec<u8> = value.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for n in [3, 1, 0x409, id, encoded.len() as u16, strings.len() as u16] {
            table.extend(n.to_be_bytes());
        }
        strings.extend(encoded);
    }
    table.extend(strings);
    let offset = bytes.len() as u32;
    bytes[record + 8..record + 12].copy_from_slice(&offset.to_be_bytes());
    bytes[record + 12..record + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    bytes.extend(table);
    Ok(bytes)
}

#[test]
fn document_fonts_ui_opens_load_sibling_fonts_before_import_and_missing_font_warning() {
    for background in [false, true] {
        let family = if background { "UI Background Document Font" } else { "UI Sync Document Font" };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("poster.ignr");
        let mut session = Session::new();
        session.execute("file.new", json!({"width":64,"height":48})).unwrap();
        session.execute("type.create", json!({"text":"Document fonts","font":family})).unwrap();
        assert!(!imagenor_engine::type_extra_cmds::missing_font_warnings(&session.active().unwrap().doc).is_empty());
        let bytes = imagenor_format::save_to_bytes(&session.active().unwrap().doc, &Default::default()).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
        std::fs::write(dir.path().join("Document Fonts/Face.ttf"), renamed_font(family).unwrap()).unwrap();
        let mut app = ImagenorApp::new(
            Session::new(),
            Services {
                import: Some(Box::new(move |_, bytes, _| {
                    assert!(imagenor_text::shared().lock().unwrap().fonts.has_family(family), "font ready before decoding");
                    imagenor_format::load_from_bytes(bytes).map(|doc| (doc, Vec::new())).map_err(|e| e.to_string())
                })),
                ..Default::default()
            },
        );
        app.background_jobs = background;
        let warnings = app.open_file(path.to_str().unwrap(), &bytes).unwrap();
        if background {
            let ctx = egui::Context::default();
            for _ in 0..2000 {
                crate::jobs_ui::tick(&mut app, &ctx);
                if !app.session.has_jobs() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(!app.session.has_jobs());
        }
        assert!(warnings.iter().all(|w| !w.contains(family)));
        assert!(imagenor_engine::type_extra_cmds::missing_font_warnings(&app.session.active().unwrap().doc).is_empty());
    }
}
