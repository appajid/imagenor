use super::*;
#[test]
fn working_profile_refreshes_rgb_pointer_and_sampler_cache_at_all_depths() {
    for depth in [8, 16, 32] {
        let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width":8,"height":8,"background":"#0000ff","depth":depth})).unwrap();
        app.run("view.colorSamplers.add", json!({"x":3,"y":3})).unwrap();
        let ctx = egui::Context::default();
        let before = sampler_readouts(&mut app);
        let first = info_working_cmyk(&app, &ctx).unwrap();
        assert!(std::sync::Arc::ptr_eq(&first, &info_working_cmyk(&app, &ctx).unwrap()));
        let rev = app.session.active().unwrap().revision;
        app.run("edit.colorSettings", json!({"workingCmyk":"gracol-2013-crpc6"})).unwrap();
        assert_eq!(app.session.active().unwrap().revision, rev);
        let converter = info_working_cmyk(&app, &ctx).unwrap();
        let expected = imagenor_engine::sampler_cmds::device_cmyk_in(&converter, [0.0, 0.0, 1.0]);
        let after = sampler_readouts(&mut app);
        assert!(!std::sync::Arc::ptr_eq(&before, &after));
        assert_ne!(before[0]["cmyk"], after[0]["cmyk"]);
        assert_eq!(after[0]["cmyk"], json!(expected));
        assert!(std::sync::Arc::ptr_eq(&after, &sampler_readouts(&mut app)));
        assert_eq!(app.run("view.colorSamplers.move", json!({"index":0,"x":4,"y":4})).unwrap()["point"]["cmyk"], json!(expected));
    }
}

#[test]
fn non_rgb_readouts_skip_working_profile_and_keep_existing_values() {
    for mode in ["cmyk", "grayscale", "lab"] {
        for depth in [8, 16, 32] {
            let mut app = ImagenorApp::new(imagenor_engine::Session::new(), Default::default());
            app.run("file.new", json!({"width":2,"height":2,"mode":mode,"depth":depth})).unwrap();
            app.run("view.colorSamplers.add", json!({"x":0,"y":0})).unwrap();
            let before = sampler_readouts(&mut app);
            app.session.color.settings.working_cmyk = "/missing/unused-profile.icc".into();
            assert!(info_working_cmyk(&app, &egui::Context::default()).is_none());
            assert_eq!(before[0]["cmyk"], app.run("view.colorSamplers.list", json!({})).unwrap()["samplers"][0]["cmyk"]);
        }
    }
}
