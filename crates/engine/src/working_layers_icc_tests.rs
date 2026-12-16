#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use super::*;
fn session(mode: &str, depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":8,"height":4,"mode":mode,"depth":depth,"background":"#804020"})).unwrap();
    s
}
/// #17199: Include ICC describes an untagged layer in the session's working space,
/// without assigning that profile to the source document or changing its samples.
#[test]
fn include_icc_uses_the_working_space_only_for_untagged_layers() {
    let export_profile = |s: &mut Session| {
        let dir = tempfile::tempdir().unwrap();
        let out = s.execute("file.export.layersToFiles", json!({"dir": dir.path().to_string_lossy(), "format": "png", "iccProfile": true})).unwrap();
        let files = out["files"].as_array().unwrap();
        assert_eq!(files.len(), 1);
        let bytes = std::fs::read(files[0].as_str().unwrap()).unwrap();
        assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 8);
        assert_eq!(u32::from_be_bytes(bytes[20..24].try_into().unwrap()), 4);
        encoded_png_icc(&bytes).expect("requested ICC is present in the encoded PNG")
    };
    for (mode, key, working, tagged) in [("rgb", "workingRgb", "prophoto-compat", "display-p3"), ("grayscale", "workingGray", "gray-gamma-2.2", "sgray")] {
        let mut s = session(mode, 8);
        s.execute("edit.assignProfile", json!({"profile": "none"})).unwrap();
        let mut settings = json!({});
        settings[key] = json!(working);
        s.execute("edit.colorSettings", settings).unwrap();
        let original = s.active().unwrap().doc.clone();
        assert!(original.icc_profile.is_none());
        let samples = imagenor_compose::flatten(&original).px.to_vec();
        let expected = s.color.working(original.mode).to_bytes();
        assert_ne!(expected, crate::color_cmds::working_profile(original.mode).to_bytes(), "{mode}: the nondefault profile must distinguish the old fallback");
        assert_eq!(export_profile(&mut s).as_slice(), expected.as_slice(), "{mode}");
        assert!(s.active().unwrap().doc.icc_profile.is_none());
        assert_eq!(imagenor_compose::flatten(&s.active().unwrap().doc).px.to_vec(), samples);

        s.execute("edit.assignProfile", json!({"profile": tagged})).unwrap();
        let own = s.active().unwrap().doc.icc_profile.clone().unwrap();
        assert_ne!(own, expected);
        assert_eq!(export_profile(&mut s).as_slice(), own.as_slice(), "{mode}: a tag wins over the working space");
        assert_eq!(s.active().unwrap().doc.icc_profile.as_deref(), Some(own.as_ref()));
        assert_eq!(imagenor_compose::flatten(&s.active().unwrap().doc).px.to_vec(), samples);
    }
    let mut s = session("rgb", 8);
    s.execute("edit.assignProfile", json!({"profile": "none"})).unwrap();
    s.execute("edit.colorSettings", json!({"workingRgb": "prophoto-compat"})).unwrap();
    let expected = s.color.working(ColorMode::Rgb).to_bytes();

    // An export may be authorized while a stored working-profile path is not. The inherited
    // job gate must run before resolving that path, including APIs without Session::execute.
    fn deny_profile_path(id: &str, params: &Value) -> crate::Result<()> {
        if id == "edit.profileInfo" && params.get("profile").and_then(Value::as_str).is_some_and(|p| p.ends_with("blocked-working.icc")) {
            return Err(EngineError::Other("denied working ICC read 17199".into()));
        }
        Ok(())
    }
    let profile_dir = tempfile::tempdir().unwrap();
    let profile_path = profile_dir.path().join("blocked-working.icc");
    std::fs::write(&profile_path, expected.as_slice()).unwrap();
    s.execute("edit.colorSettings", json!({"workingRgb": profile_path.to_string_lossy()})).unwrap();
    let _authorization = crate::jobs::render_authorization_scope(Some(deny_profile_path));

    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 2, "height": 2})).unwrap();
    s.execute("select.float", json!({"dx": 2})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some());
    let document = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let history = s.active().unwrap().history.past_len();

    let mut writes = 0;
    let error = export_layers_report_with(&s, &json!({"format": "png", "iccProfile": true}), |_, _| {
        writes += 1;
        Ok(())
    })
    .unwrap_err();
    assert!(error.to_string().contains("denied working ICC read 17199"));
    assert_eq!(writes, 0, "a rejected implicit profile read must not produce a layer file");
    assert!(s.active().unwrap().doc.icc_profile.is_none());
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "a denied profile read leaves the move floating");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &document));
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.active().unwrap().history.past_len(), history, "no History step is added");

    let output = tempfile::tempdir().unwrap();
    let error = s.execute("file.export.layersToFiles", json!({"dir": output.path().to_string_lossy(), "format": "png", "iccProfile": true})).unwrap_err();
    assert!(error.to_string().contains("denied working ICC read 17199"));
    assert_eq!(std::fs::read_dir(output.path()).unwrap().count(), 0);
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "a denied profile read leaves the move floating");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &document));
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.active().unwrap().history.past_len(), history, "no History step is added");
}

#[test]
fn layer_icc_option_omits_profiles_and_rejects_wrong_types() {
    let mut s = session("rgb", 8);
    s.execute("edit.assignProfile", json!({"profile":"display-p3"})).unwrap();
    for format in ["png", "psd", "psb", "tiff"] {
        let mut files = Vec::new();
        export_layers_report_with(&s, &json!({"format":format,"iccProfile":false}), |_, bytes| {
            files.push(bytes.to_vec());
            Ok(())
        })
        .unwrap();
        assert_eq!(files.len(), 1);
        if matches!(format, "psd" | "psb") {
            let file = imagenor_psd::PsdFile::from_bytes(&files[0]).unwrap();
            assert!(file.resource(1039).is_none());
        } else {
            assert!(imagenor_codecs::decode(&files[0]).unwrap().icc.is_none());
        }
    }
    assert!(export_layers_report_with(&s, &json!({"iccProfile":"yes"}), |_, _| Ok(())).is_err());
}

// Check both the full PNG decoder and an independent zlib oracle.
fn encoded_png_icc(bytes: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let decoded = imagenor_codecs::decode(bytes).expect("complete exported PNG decodes without stripping ICC");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let mut at = 8;
    while let Some(head) = bytes.get(at..at + 8) {
        let len = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
        let data = &bytes[at + 8..at + 8 + len];
        if &head[4..8] == b"iCCP" {
            let offset = data.iter().position(|b| *b == 0).unwrap() + 1;
            assert_eq!(data[offset], 0);
            let mut out = Vec::new();
            flate2::read::ZlibDecoder::new(&data[offset + 1..]).take(1 << 20).read_to_end(&mut out).unwrap();
            assert_eq!(out.len(), u32::from_be_bytes(out[..4].try_into().unwrap()) as usize);
            assert_eq!(decoded.icc.as_deref(), Some(out.as_slice()));
            return Some(out);
        }
        at += 12 + len;
    }
    assert!(decoded.icc.is_none());
    None
}
