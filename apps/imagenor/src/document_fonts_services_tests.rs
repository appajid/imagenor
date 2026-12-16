//! The desktop control path uses its read capability before decoding type layers.
use imagenor_engine::Session;
use imagenor_ui_egui::{ImagenorApp, control};
use serde_json::json;
/// Inter renamed in memory to `family`, so each test has a family nothing else installs.
fn renamed_font(family: &str) -> std::io::Result<Vec<u8>> {
    let mut bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts/Inter-Regular.ttf"))?;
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

struct TestDir(std::path::PathBuf);
impl TestDir {
    fn new() -> std::io::Result<Self> {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(std::io::Error::other)?.as_nanos();
        let path = std::env::temp_dir().join(format!("imagenor-document-fonts-desktop-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn document_fonts_desktop_control_activates_fonts_inside_its_read_authority() {
    for allowed in [false, true] {
        let family = if allowed { "Desktop Scoped Document Font" } else { "Desktop Denied Document Font" };
        let dir = TestDir::new().unwrap();
        let mut source = Session::new();
        source.execute("file.new", json!({"width":64,"height":48})).unwrap();
        source.execute("type.create", json!({"text":"Document fonts","font":family})).unwrap();
        let source = source.active().unwrap().doc.clone();
        assert!(!imagenor_engine::type_extra_cmds::missing_font_warnings(&source).is_empty());
        let bytes = imagenor_format::save_to_bytes(&source, &Default::default()).unwrap();
        std::fs::write(dir.path().join("poster.ignr"), &bytes).unwrap();
        std::fs::create_dir(dir.path().join("Document Fonts")).unwrap();
        std::fs::write(dir.path().join("Document Fonts/Face.ttf"), renamed_font(family).unwrap()).unwrap();
        let workspace = allowed.then(|| imagenor_automation::AuthorizedWorkspace::new(Some(dir.path()), None).unwrap());
        let mut native = super::native(workspace);
        let services = imagenor_ui_egui::Services {
            import: native.import.take(),
            automation_read: native.automation_read.take(),
            automation_open_pcraft: native.automation_open_pcraft.take(),
            automation_authorize: native.automation_authorize.take(),
            automation_command: native.automation_command.take(),
            ..Default::default()
        };
        let mut app = ImagenorApp::new(Session::new(), services);
        let (request, _) = control::ControlRequest::new("app.open", json!({"path":"poster.ignr"}));
        let control::Outcome::Done(reply) = control::handle(&mut app, &egui::Context::default(), &request) else { panic!("expected immediate desktop open") };
        assert_eq!(reply["ok"], allowed, "{reply}");
        if allowed {
            assert!(imagenor_engine::type_extra_cmds::missing_font_warnings(&app.session.active().unwrap().doc).is_empty());
            assert_eq!(app.session.active().unwrap().doc.layers.len(), source.layers.len());
        } else {
            assert!(app.session.documents().is_empty());
            assert!(!imagenor_engine::type_extra_cmds::missing_font_warnings(&source).is_empty());
        }
    }
}
