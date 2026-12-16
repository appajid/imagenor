//! Native Save Images options and completion routing, adapted from PhotoCraft #22287.
use super::*;
use imagenor_engine::file_cmds::{RAW_SAVE_IMAGES, raw_save_formats, raw_save_problem, save_raw_images};
use imagenor_engine::raw_save_options::*;
pub(super) struct Prompt {
    options: SaveImagesOptions,
}
pub(crate) struct RawSaveJob {
    job: imagenor_engine::jobs::JobId,
    stopping: bool,
    close_after: bool,
}
pub(super) fn park(app: &mut ImagenorApp) -> Result<(), String> {
    if app.raw_save_images.is_some() {
        return Err("Save Images is already running".into());
    }
    let d = app.camera_raw.as_mut().ok_or("Camera Raw is closed")?;
    if d.filmstrip.is_none() {
        return Err("Save Images applies only to RAW files".into());
    }
    d.save_prompt = Some(Prompt { options: app.ui.camera_raw_save_options.clone() });
    Ok(())
}
pub(super) fn validate(app: &ImagenorApp, value: &Value) -> Result<SaveImagesOptions, String> {
    if app.raw_save_images.is_some() {
        return Err("Save Images is already running".into());
    }
    if app.camera_raw.as_ref().is_none_or(|d| d.filmstrip.is_none()) {
        return Err("Save Images applies only to RAW files".into());
    }
    let options = if value == &Value::Bool(true) {
        app.ui.camera_raw_save_options.clone()
    } else {
        serde_json::from_value::<SaveImagesOptions>(value.clone()).map_err(|e| format!("Save Images options: {e}"))?
    };
    if let Some(problem) = raw_save_problem(&options) {
        return Err(problem);
    }
    Ok(options)
}
pub(super) fn start(app: &mut ImagenorApp, value: &Value) -> Result<Value, String> {
    let options = validate(app, value)?;
    let d = app.camera_raw.as_mut().ok_or("Camera Raw is closed")?;
    batch::publish(d)?;
    let f = d.filmstrip.as_ref().ok_or("Save Images applies only to RAW files")?;
    let inputs = f.save_inputs();
    let params =
        json!({"options":options,"files":inputs.iter().map(|i|json!({"path":i.path,"settings":i.settings,"demosaic":i.demosaic.id()})).collect::<Vec<_>>()});
    if let Some(gate) = app.session.authorize {
        gate(RAW_SAVE_IMAGES, &params).map_err(|e| e.to_string())?;
    }
    let prefs = app.session.prefs().clone();
    let remembered = options.clone();
    let work = move |ctx: &imagenor_engine::jobs::JobCtx| Ok(save_raw_images(&prefs, &inputs, &options, ctx));
    let started = if app.background_jobs {
        app.session.start_job(RAW_SAVE_IMAGES, params, "Save Images", false, work, |_, v| Ok(v)).map_err(|e| e.to_string())?
    } else {
        imagenor_engine::jobs::Started::Done(work(&imagenor_engine::jobs::JobCtx::new()).map_err(|e: imagenor_engine::EngineError| e.to_string())?)
    };
    app.ui.camera_raw_save_options = remembered;
    if let Some(d) = app.camera_raw.as_mut() {
        d.save_prompt = None;
    }
    match started {
        imagenor_engine::jobs::Started::Done(report) => {
            finish(app, &report);
            Ok(report)
        }
        imagenor_engine::jobs::Started::Job(job) => {
            app.raw_save_images = Some(RawSaveJob { job, stopping: false, close_after: false });
            Ok(json!({"job":job.0,"pending":true}))
        }
    }
}
fn finish(app: &mut ImagenorApp, report: &Value) {
    let saved = report.get("files").and_then(Value::as_array).map_or(0, Vec::len);
    let errors = report.get("errors").and_then(Value::as_array).map_or(0, Vec::len);
    let stopped = report.get("stopped").and_then(Value::as_bool) == Some(true);
    if let Some(begin) = report.get("nextBegin").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()) {
        app.ui.camera_raw_save_options.begin = begin;
    }
    app.ui.camera_raw_save_result = Some(report.clone());
    app.ui.status = if stopped {
        format!("Stopped Saving ({saved} saved)")
    } else {
        format!("Saved {saved} image(s){}", if errors == 0 { String::new() } else { format!("; {errors} failed") })
    };
    app.ui.status_error = errors > 0 && !stopped;
}
pub(super) fn on_event(app: &mut ImagenorApp, event: &imagenor_engine::jobs::JobEvent) -> bool {
    if app.raw_save_images.as_ref().is_none_or(|j| j.job != event.id) {
        return false;
    }
    let Some(job) = app.raw_save_images.take() else { return false };
    match &event.outcome {
        imagenor_engine::jobs::JobOutcome::Done(report) => finish(app, report),
        imagenor_engine::jobs::JobOutcome::Failed(error) => {
            app.ui.status = error.clone();
            app.ui.status_error = true;
            app.ui.camera_raw_save_result = Some(json!({"error":error}));
        }
        imagenor_engine::jobs::JobOutcome::Cancelled => {
            app.ui.status = "Stopped Saving".into();
            app.ui.status_error = false;
        }
    }
    if job.close_after {
        super::cancel(app);
    }
    true
}
pub(super) fn stop(app: &mut ImagenorApp) {
    if let Some(job) = app.raw_save_images.as_mut()
        && app.session.cancel_job(job.job)
    {
        job.stopping = true;
    }
}
pub(super) fn defer_close(app: &mut ImagenorApp) -> bool {
    let Some(job) = app.raw_save_images.as_mut() else { return false };
    job.close_after = true;
    if app.session.cancel_job(job.job) {
        job.stopping = true;
    }
    true
}
pub(super) fn progress(app: &ImagenorApp) -> Option<(f32, bool)> {
    let job = app.raw_save_images.as_ref()?;
    let info = app.session.job(job.job)?;
    Some((info.progress, job.stopping))
}
pub(super) fn status(app: &ImagenorApp) -> Value {
    match &app.raw_save_images {
        Some(j) => json!({"job":j.job.0,"pending":true,"stopping":j.stopping}),
        None => json!({"pending":false,"last":app.ui.camera_raw_save_result}),
    }
}
fn format_label(format: SaveFormat) -> &'static str {
    match format {
        SaveFormat::Jpeg => "JPEG",
        SaveFormat::Tiff => "TIFF",
        SaveFormat::Psd => "PSD",
        SaveFormat::Png => "PNG",
        SaveFormat::JpegXl => "JPEG XL",
        SaveFormat::Avif => "AVIF",
        SaveFormat::OpenExr => "OpenEXR",
        _ => "DNG",
    }
}
fn naming(ui: &mut egui::Ui, options: &mut SaveImagesOptions) {
    options.parts.resize(NAME_PARTS, None);
    for (at, part) in options.parts.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let mut kind = match part {
                None => 0,
                Some(NamePart::Text(_)) => 1,
                Some(NamePart::Name(NameCase::AsIs)) => 2,
                Some(NamePart::Name(NameCase::Lower)) => 3,
                Some(NamePart::Name(NameCase::Upper)) => 4,
                Some(NamePart::Serial { .. }) => 5,
                Some(NamePart::SerialLetter { upper: true }) => 6,
                Some(NamePart::SerialLetter { upper: false }) => 7,
                Some(NamePart::Date(_)) => 8,
                _ => 0,
            };
            if widgets::dropdown(
                ui,
                &format!("raw-name-part-{at}"),
                &mut kind,
                &[
                    (0, "None"),
                    (1, "Text"),
                    (2, "Document Name"),
                    (3, "Document Name (lower case)"),
                    (4, "Document Name (UPPER CASE)"),
                    (5, "Serial Number"),
                    (6, "Serial Letter (UPPER CASE)"),
                    (7, "Serial Letter (lower case)"),
                    (8, "Date"),
                ],
                220.0,
            ) {
                *part = match kind {
                    1 => Some(NamePart::Text(String::new())),
                    2 => Some(NamePart::Name(NameCase::AsIs)),
                    3 => Some(NamePart::Name(NameCase::Lower)),
                    4 => Some(NamePart::Name(NameCase::Upper)),
                    5 => Some(NamePart::Serial { digits: 3 }),
                    6 => Some(NamePart::SerialLetter { upper: true }),
                    7 => Some(NamePart::SerialLetter { upper: false }),
                    8 => Some(NamePart::Date(DateOrder::Yyyymmdd)),
                    _ => None,
                };
            }
            match part {
                Some(NamePart::Text(text)) => {
                    ui.text_edit_singleline(text);
                }
                Some(NamePart::Serial { digits }) => {
                    ui.label("Digits:");
                    ui.add(egui::DragValue::new(digits).range(1..=MAX_SERIAL_DIGITS));
                }
                Some(NamePart::Date(order)) => {
                    widgets::dropdown(
                        ui,
                        &format!("raw-name-date-{at}"),
                        order,
                        &[
                            (DateOrder::Yyyymmdd, "YYYYMMDD"),
                            (DateOrder::Ddmmyy, "DDMMYY"),
                            (DateOrder::Mmddyy, "MMDDYY"),
                            (DateOrder::Yymmdd, "YYMMDD"),
                            (DateOrder::Yyddmm, "YYDDMM"),
                            (DateOrder::Ddmm, "DDMM"),
                            (DateOrder::Mmdd, "MMDD"),
                        ],
                        130.0,
                    );
                }
                _ => {}
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label("Begin Numbering:");
        ui.add_enabled(options.numbers(), egui::DragValue::new(&mut options.begin).range(1..=u32::MAX));
        ui.label("Extension:");
        widgets::dropdown(
            ui,
            "raw-extension-case",
            &mut options.extension,
            &[(ExtensionCase::Lower, "lower case"), (ExtensionCase::Upper, "UPPER CASE")],
            130.0,
        );
    });
}
fn controls(ui: &mut egui::Ui, options: &mut SaveImagesOptions) -> bool {
    let before = options.clone();
    let mut browse = false;
    widgets::section_label(ui, "Destination");
    widgets::dropdown(
        ui,
        "raw-save-destination",
        &mut options.destination,
        &[(SaveDestination::SameLocation, "Save in Same Location"), (SaveDestination::NewLocation, "Save in New Location")],
        250.0,
    );
    if options.destination == SaveDestination::NewLocation {
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut options.folder);
            browse = ui.button("Choose Folder…").clicked();
        });
    }
    ui.separator();
    widgets::section_label(ui, "File Naming");
    naming(ui, options);
    ui.separator();
    widgets::section_label(ui, "Format");
    let formats: Vec<_> = raw_save_formats().into_iter().map(|f| (f, format_label(f))).collect();
    widgets::dropdown(ui, "raw-save-format", &mut options.format, &formats, 200.0);
    if options.format == SaveFormat::Jpeg {
        ui.horizontal(|ui| {
            ui.label("Quality:");
            ui.add(egui::Slider::new(&mut options.quality, 0..=MAX_QUALITY));
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut options.limit_size, "Limit File Size To:");
            ui.add_enabled(options.limit_size, egui::DragValue::new(&mut options.limit_kb).range(1..=1_000_000).suffix(" KB"));
        });
    }
    ui.add_enabled_ui(false, |ui| {
        let mut all = true;
        ui.checkbox(&mut all, "Keep All Metadata");
        let mut location = false;
        ui.checkbox(&mut location, "Remove Location Info");
    });
    ui.separator();
    widgets::section_label(ui, "Color Space");
    widgets::dropdown(
        ui,
        "raw-save-space",
        &mut options.space,
        &[
            (SaveSpace::Srgb, "sRGB"),
            (SaveSpace::DisplayP3, "Display P3"),
            (SaveSpace::AdobeRgb, "Adobe RGB (1998) compatible"),
            (SaveSpace::ProPhoto, "ProPhoto RGB compatible"),
        ],
        280.0,
    );
    ui.horizontal(|ui| {
        ui.label("Depth:");
        let mut depth = options.bits();
        ui.add_enabled_ui(!options.format.eight_bit_only(), |ui| {
            if widgets::dropdown(ui, "raw-save-depth", &mut depth, &[(SaveDepth::Bits8, "8 Bits/Channel"), (SaveDepth::Bits16, "16 Bits/Channel")], 170.0) {
                options.depth = depth;
            }
        });
        ui.label("Intent:");
        widgets::dropdown(
            ui,
            "raw-save-intent",
            &mut options.intent,
            &[
                (SaveIntent::Perceptual, "Perceptual"),
                (SaveIntent::Relative, "Relative Colorimetric"),
                (SaveIntent::Saturation, "Saturation"),
                (SaveIntent::Absolute, "Absolute Colorimetric"),
            ],
            170.0,
        );
    });
    ui.separator();
    widgets::section_label(ui, "Image Sizing");
    ui.checkbox(&mut options.resize, "Resize to Fit");
    ui.add_enabled_ui(options.resize, |ui| {
        widgets::dropdown(
            ui,
            "raw-save-fit",
            &mut options.fit,
            &[
                (SaveFit::WidthHeight, "Width & Height"),
                (SaveFit::Dimensions, "Dimensions"),
                (SaveFit::LongSide, "Long Side"),
                (SaveFit::ShortSide, "Short Side"),
                (SaveFit::Megapixels, "Megapixels"),
                (SaveFit::Percentage, "Percentage"),
            ],
            210.0,
        );
        ui.horizontal(|ui| match options.fit {
            SaveFit::LongSide | SaveFit::ShortSide => {
                ui.add(egui::DragValue::new(&mut options.side).range(1..=100_000).suffix(" px"));
            }
            SaveFit::Megapixels => {
                ui.add(egui::DragValue::new(&mut options.megapixels).range(0.01..=128.0).suffix(" MP"));
            }
            SaveFit::Percentage => {
                ui.add(egui::DragValue::new(&mut options.percent).range(0.01..=1000.0).suffix(" %"));
            }
            _ => {
                ui.add(egui::DragValue::new(&mut options.width).range(1..=100_000).suffix(" px"));
                ui.label("×");
                ui.add(egui::DragValue::new(&mut options.height).range(1..=100_000).suffix(" px"));
            }
        });
        ui.checkbox(&mut options.dont_enlarge, "Don't Enlarge");
    });
    ui.horizontal(|ui| {
        ui.label("Resolution:");
        ui.add(egui::DragValue::new(&mut options.resolution).range(1..=10_000).suffix(" pixels/inch"));
    });
    ui.separator();
    widgets::section_label(ui, "Output Sharpening");
    ui.checkbox(&mut options.sharpen, "Sharpen For:");
    ui.add_enabled_ui(options.sharpen, |ui| {
        ui.horizontal(|ui| {
            widgets::dropdown(
                ui,
                "raw-save-sharpen-for",
                &mut options.sharpen_for,
                &[(SharpenFor::Screen, "Screen"), (SharpenFor::MattePaper, "Matte Paper"), (SharpenFor::GlossyPaper, "Glossy Paper")],
                180.0,
            );
            widgets::dropdown(
                ui,
                "raw-save-sharpen-amount",
                &mut options.amount,
                &[(SharpenAmount::Low, "Low"), (SharpenAmount::Standard, "Standard"), (SharpenAmount::High, "High")],
                130.0,
            );
        });
    });
    if *options != before {
        options.preset = SavePreset::Custom;
    }
    browse
}
pub(super) fn show(app: &mut ImagenorApp, ctx: &egui::Context) {
    let Some(mut prompt) = app.camera_raw.as_mut().and_then(|d| d.save_prompt.take()) else { return };
    let mut save = false;
    let mut cancel = false;
    let mut browse = false;
    let modal = egui::Modal::new(egui::Id::new("raw-save-images-options")).show(ctx, |ui| {
        ui.set_width(610.0);
        ui.heading("Save Images");
        egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 160.0).max(160.0)).show(ui, |ui| {
            browse = controls(ui, &mut prompt.options);
        });
        if let Some(problem) = raw_save_problem(&prompt.options) {
            ui.label(egui::RichText::new(problem).color(Tokens::get(ctx).text));
        }
        if let Some(role) = widgets::dialog_buttons(
            ui,
            &[
                widgets::DialogButton::new(widgets::ButtonRole::Default, "Save", 84.0).enabled(raw_save_problem(&prompt.options).is_none()),
                widgets::DialogButton::new(widgets::ButtonRole::Cancel, "Cancel", 84.0),
            ],
        ) {
            save = role == widgets::ButtonRole::Default;
            cancel = role == widgets::ButtonRole::Cancel;
        }
    });
    cancel |= modal.should_close();
    if save {
        let options = serde_json::to_value(&prompt.options);
        match options.map_err(|e| e.to_string()).and_then(|v| start(app, &v)) {
            Ok(_) => {}
            Err(e) => {
                app.ui.status = e;
                app.ui.status_error = true;
                if let Some(d) = app.camera_raw.as_mut() {
                    d.save_prompt = Some(prompt);
                }
            }
        }
    } else if !cancel {
        if let Some(d) = app.camera_raw.as_mut() {
            d.save_prompt = Some(prompt);
        }
        if browse {
            let result = app.ask_folder(|app, folder| {
                let d = app.camera_raw.as_mut().ok_or("Camera Raw is closed")?;
                let p = d.save_prompt.as_mut().ok_or("Save Images is closed")?;
                p.options.folder = folder;
                Ok(Value::Null)
            });
            if let Err(e) = result {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
    }
}

/// Feedback remains visible inside RAW Develop's own modal window.
pub(super) fn summary(app: &ImagenorApp) -> Option<(String, String, bool)> {
    if app.raw_save_images.is_some() {
        return None;
    }
    let report = app.ui.camera_raw_save_result.as_ref()?;
    let saved = report.get("files").and_then(Value::as_array).map_or(0, Vec::len);
    let errors = report.get("errors").and_then(Value::as_array);
    let warnings = report.get("warnings").and_then(Value::as_array);
    let failed = errors.map_or(0, Vec::len);
    let noun = if report["kind"] == "settings" { "settings file(s)" } else { "image(s)" };
    let stopped = report["stopped"] == true;
    let label = format!("{}: {saved} {noun}; {failed} failed", if stopped { "Stopped" } else { "Last save" });
    let details = errors
        .into_iter()
        .flatten()
        .chain(warnings.into_iter().flatten())
        .filter_map(|v| v.get("error").or_else(|| v.get("warning")).and_then(Value::as_str))
        .take(8)
        .collect::<Vec<_>>()
        .join("\n");
    let details = report.get("error").and_then(Value::as_str).unwrap_or(&details).to_owned();
    let error = failed > 0 || report.get("error").is_some();
    Some((label, details, error))
}
