use imagenor_automation::{AuthorizedWorkspace, Headless};
use std::path::Path;
/// Inter renamed in memory to `family`, so each test has a family nothing else installs.
fn renamed_font(family: &str) -> Vec<u8> {
    let mut bytes = imagenor_text::fonts::INTER_REGULAR.to_vec();
    let count = u16::from_be_bytes([bytes[4], bytes[5]]) as usize;
    let record = (0..count).map(|i| 12 + i * 16).find(|r| &bytes[*r..*r + 4] == b"name").unwrap();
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
    bytes
}

fn write_png(path: &Path) {
    let image = imagenor_codecs::Image::from_u8(2, 2, imagenor_codecs::ChannelLayout::Rgba, [32, 64, 128, 255].repeat(4)).unwrap();
    std::fs::write(path, imagenor_codecs::encode(&image, imagenor_codecs::Format::Png, &Default::default()).unwrap()).unwrap();
}

#[test]
fn document_fonts_trusted_and_scoped_opens_report_activated_families() {
    for scoped in [false, true] {
        let family = if scoped { "Scoped Document Font" } else { "Trusted Document Font" };
        let dir = tempfile::tempdir().unwrap();
        let doc = dir.path().join("poster.png");
        write_png(&doc);
        std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
        std::fs::write(dir.path().join("Document Fonts/Face.ttf"), renamed_font(family)).unwrap();
        let mut app = if scoped { Headless::with_workspace(AuthorizedWorkspace::new(Some(dir.path()), None).unwrap()) } else { Headless::trusted_local() };
        let result = app.open(if scoped { Path::new("poster.png") } else { &doc }).unwrap();
        assert!(result["documentFonts"].as_array().unwrap().iter().any(|f| f == family));
        assert!(imagenor_text::shared().lock().unwrap().fonts.has_family(family));
        let again = app.open(if scoped { Path::new("poster.png") } else { &doc }).unwrap();
        assert_eq!(again["documentFonts"], result["documentFonts"]);
    }
}
#[test]
fn document_fonts_no_read_authority_does_not_activate_fonts() {
    let dir = tempfile::tempdir().unwrap();
    let doc = dir.path().join("poster.png");
    write_png(&doc);
    std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
    let family = "Denied Document Font";
    std::fs::write(dir.path().join("Document Fonts/Face.ttf"), renamed_font(family)).unwrap();
    assert!(Headless::new().open(&doc).is_err());
    assert!(AuthorizedWorkspace::default().activate_document_fonts(doc.to_str().unwrap()).is_empty());
    assert!(!imagenor_text::shared().lock().unwrap().fonts.has_family(family));
}
#[cfg(unix)]
#[test]
fn document_fonts_scoped_reads_stay_inside_the_documents_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("poster/Document Fonts")).unwrap();
    std::fs::create_dir(dir.path().join("other")).unwrap();
    write_png(&dir.path().join("poster/art.png"));
    let family = "Other Folder Document Font";
    std::fs::write(dir.path().join("other/Face.ttf"), renamed_font(family)).unwrap();
    std::os::unix::fs::symlink("../../other/Face.ttf", dir.path().join("poster/Document Fonts/Linked.ttf")).unwrap();
    let mut app = Headless::with_workspace(AuthorizedWorkspace::new(Some(dir.path()), None).unwrap());
    let result = app.open(Path::new("poster/art.png")).unwrap();
    assert_eq!(result["documentFonts"], serde_json::json!([]));
    assert!(!imagenor_text::shared().lock().unwrap().fonts.has_family(family));
}
#[test]
fn document_fonts_scoped_registration_reloads_a_replaced_file() {
    let dir = tempfile::tempdir().unwrap();
    write_png(&dir.path().join("poster.png"));
    std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
    let font = dir.path().join("Document Fonts/Face.ttf");
    let mut app = Headless::with_workspace(AuthorizedWorkspace::new(Some(dir.path()), None).unwrap());
    for family in ["Scoped Font First", "Scoped Font Replacement"] {
        std::fs::write(&font, renamed_font(family)).unwrap();
        let result = app.open(Path::new("poster.png")).unwrap();
        assert!(result["documentFonts"].as_array().unwrap().iter().any(|f| f == family));
    }
}
