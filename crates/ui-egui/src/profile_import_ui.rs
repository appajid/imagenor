//! Import user-supplied ICC profiles from Color Settings and Proof Setup.
use crate::ImagenorApp;
use serde_json::{Map, Value, json};

pub(crate) fn owns(fields: &Map<String, Value>) -> bool {
    matches!(fields.get("__command").and_then(Value::as_str), Some("edit.colorSettings" | "view.proofSetup"))
}

fn imported_field(command: &str, space: &str, class: &str) -> Option<&'static str> {
    match (command, space, class) {
        ("view.proofSetup", _, _) => Some("profile"),
        ("edit.colorSettings", "cmyk", _) => Some("workingCmyk"),
        ("edit.colorSettings", "gray", _) => Some("workingGray"),
        ("edit.colorSettings", "rgb", "display" | "colorSpace") => Some("workingRgb"),
        _ => None,
    }
}

fn select_import(app: &mut ImagenorApp, id: u64, command: &str, imported: &Value) -> bool {
    let Some(path) = imported.get("path").and_then(Value::as_str) else { return false };
    let space = imported.get("colorSpace").and_then(Value::as_str).unwrap_or("");
    let class = imported.get("class").and_then(Value::as_str).unwrap_or("");
    let Some(field) = imported_field(command, space, class) else { return false };
    let Some(dialog) = app.ui.dialogs.iter().find(|d| d.id == id && d.fields.get("__command").and_then(Value::as_str) == Some(command)) else { return false };
    if field == "workingRgb" {
        let mut settings = app.session.color.settings.clone();
        settings.working_rgb = path.into();
        if let Some(intent) = dialog.fields.get("intent").and_then(Value::as_str) {
            settings.intent = intent.into();
        }
        if imagenor_engine::color_cmds::validate_settings(&settings).is_err() {
            return false;
        }
    }
    if let Some(dialog) = app.ui.dialog_mut(id) {
        dialog.fields.insert(field.into(), json!(path));
        return true;
    }
    false
}

fn finish_profile_load(app: &mut ImagenorApp, id: u64, command: &str, imported: &Value) {
    let selected = select_import(app, id, command, imported);
    let description = imported
        .get("description")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| imported.get("path").and_then(Value::as_str))
        .unwrap_or("ICC profile");
    app.ui.status_error = false;
    app.ui.status = if command == "edit.colorSettings" && !selected {
        crate::i18n::fmt(tl!("Imported {profile}. It cannot be selected as a working space in Color Settings."), &[("profile", description)])
    } else {
        description.to_owned()
    };
}

pub(crate) fn load(app: &mut ImagenorApp, id: u64) -> Result<Value, String> {
    let command = app
        .ui
        .dialogs
        .iter()
        .find(|d| d.id == id && owns(&d.fields))
        .and_then(|d| d.fields.get("__command"))
        .and_then(Value::as_str)
        .ok_or("the profile dialog was closed")?
        .to_owned();
    let initial_dir = crate::file_dialog::last_used_dir(&app.ui.recent_files);
    app.ask_file(
        crate::file_dialog::FileDialogRequest::Open { multiple: false, initial_dir, extensions: Some(vec!["icc".into(), "icm".into()]) },
        move |app, picked| {
            if !app.ui.dialogs.iter().any(|d| d.id == id && d.fields.get("__command").and_then(Value::as_str) == Some(command.as_str())) {
                return Ok(Value::Null);
            }
            let crate::file_dialog::FileDialogAnswer::Paths(paths) = picked else { return Err("ICC imports require a file on disk".into()) };
            let path = paths.first().ok_or("no ICC file selected")?;
            let name = std::path::Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            let imported = app.run("edit.importProfile", json!({"path": path, "name": name}))?;
            finish_profile_load(app, id, &command, &imported);
            Ok(imported)
        },
    )
}

pub(crate) fn buttons(app: &mut ImagenorApp, ui: &mut egui::Ui, id: u64) {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    if ui.button(tl!("Load…")).clicked()
        && let Err(e) = load(app, id)
        && e != crate::file_dialog::CANCELLED
    {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn imported_profiles_select_compatible_fields() {
        assert_eq!(imported_field("view.proofSetup", "rgb", "input"), Some("profile"));
        for class in ["display", "colorSpace"] {
            assert_eq!(imported_field("edit.colorSettings", "rgb", class), Some("workingRgb"));
        }
        for class in ["input", "output"] {
            assert_eq!(imported_field("edit.colorSettings", "rgb", class), None);
        }
        assert_eq!(imported_field("edit.colorSettings", "cmyk", "output"), Some("workingCmyk"));
        assert_eq!(imported_field("edit.colorSettings", "gray", "display"), Some("workingGray"));
        assert_eq!(imported_field("edit.assignProfile", "rgb", "display"), None);
    }
}

#[cfg(test)]
mod picker_tests {
    use super::*;
    #[test]
    fn load_imports_selects_and_closed_dialog_does_not_import() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("custom.icm");
        std::fs::write(&source, imagenor_cms::Builtin::Srgb.profile().to_bytes().as_slice()).unwrap();
        let profiles = dir.path().join("Profiles");
        imagenor_engine::installed_profiles::set_user_dir(Some(profiles.clone()));
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                imagenor_engine::installed_profiles::set_user_dir(None);
            }
        }
        let _reset = Reset;
        let path = source.to_string_lossy().into_owned();
        let services = crate::Services {
            file_dialog: Some(Box::new(move |request, _, reply| {
                assert!(matches!(request, crate::FileDialogRequest::Open { extensions: Some(ref e), .. } if e == &["icc", "icm"]));
                reply.send(Some(crate::FileDialogAnswer::Paths(vec![path.clone()])));
            })),
            ..Default::default()
        };
        let mut app = ImagenorApp::new(imagenor_engine::Session::new(), services);
        let id = crate::filter_dialog::open(&mut app, "edit.colorSettings").unwrap();
        load(&mut app, id).unwrap();
        app.poll_file_dialog(&egui::Context::default(), None);
        assert!(!app.ui.status_error, "{}", app.ui.status);
        let dialog = app.ui.dialogs.iter().find(|d| d.id == id).unwrap();
        let imported = dialog.fields["workingRgb"].as_str().unwrap();
        assert!(std::path::Path::new(imported).starts_with(&profiles));
        assert_eq!(std::fs::read(imported).unwrap(), std::fs::read(&source).unwrap());
        assert!(imagenor_engine::installed_profiles::installed().iter().any(|i| i.path == imported));
        load(&mut app, id).unwrap();
        app.ui.dialogs.retain(|d| d.id != id);
        std::fs::remove_dir_all(&profiles).unwrap();
        app.poll_file_dialog(&egui::Context::default(), None);
        assert!(!profiles.exists());
    }
}

#[cfg(test)]
mod feedback_tests {
    use super::*;
    #[test]
    fn color_settings_reports_profiles_it_installed_without_selecting() {
        let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
        let id = crate::filter_dialog::open(&mut app, "edit.colorSettings").unwrap();
        let previous = app.ui.dialogs.iter().find(|d| d.id == id).unwrap().fields["workingRgb"].clone();

        for (class, path, description) in [
            ("input", "scanner.icc", "Scanner RGB"),
            ("output", "printer.icc", "Printer RGB"),
            // Classified as RGB by the import result, but it cannot satisfy working RGB validation.
            ("display", "gray-gamma-2.2", "Unusable display profile"),
        ] {
            app.ui.status_error = true;
            finish_profile_load(&mut app, id, "edit.colorSettings", &json!({"class": class, "colorSpace": "rgb", "path": path, "description": description}));
            assert_eq!(app.ui.dialogs.iter().find(|d| d.id == id).unwrap().fields["workingRgb"].clone(), previous);
            assert!(!app.ui.status_error, "the file was successfully copied");
            assert_eq!(app.ui.status, format!("Imported {description}. It cannot be selected as a working space in Color Settings."));
        }

        finish_profile_load(
            &mut app,
            id,
            "edit.colorSettings",
            &json!({"class": "display", "colorSpace": "rgb", "path": "display-p3", "description": "Display P3"}),
        );
        assert_eq!(app.ui.dialogs.iter().find(|d| d.id == id).unwrap().fields["workingRgb"].clone(), json!("display-p3"));
        assert_eq!(app.ui.status, "Display P3");
    }

    #[test]
    fn proof_setup_still_selects_the_installed_profile() {
        let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        let id = crate::filter_dialog::open(&mut app, "view.proofSetup").unwrap();
        finish_profile_load(
            &mut app,
            id,
            "view.proofSetup",
            &json!({"class": "input", "colorSpace": "rgb", "path": "scanner.icc", "description": "Scanner RGB"}),
        );
        assert_eq!(app.ui.dialogs.iter().find(|d| d.id == id).unwrap().fields["profile"].clone(), json!("scanner.icc"));
        assert_eq!(app.ui.status, "Scanner RGB");
    }
}
