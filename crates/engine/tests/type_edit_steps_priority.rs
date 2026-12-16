use imagenor_doc::{LayerContent, LayerId};
use imagenor_engine::Session;
use serde_json::{Value, json};
fn fixture() -> (Session, u64) {
    let mut s = Session::new();
    s.execute("file.new", json!({"width":64,"height":48})).unwrap();
    let id = s.execute("type.create", json!({"text":"A","size":12})).unwrap()["layer"].as_u64().unwrap();
    (s, id)
}
fn text(s: &Session, id: u64) -> String {
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("type") };
    t.text.clone()
}
fn append(s: &mut Session, id: u64, value: &str) {
    let n = text(s, id).chars().count();
    s.execute("type.edit", json!({"layer":id,"replace":{"start":n,"end":n,"text":value},"coalesce":"type-test"})).unwrap();
}
fn step(s: &mut Session, forward: bool) -> Value {
    s.execute("type.editStep", json!({"session":"type-test","direction":if forward {"forward"}else{"back"}})).unwrap()
}
#[test]
fn type_edit_steps_intermediate_unicode_steps_preserve_one_history_group_and_whole_undo() {
    let (mut s, id) = fixture();
    let count = s.active().unwrap().history.entries().len();
    append(&mut s, id, "क");
    append(&mut s, id, "़");
    append(&mut s, id, "🌿");
    assert_eq!(s.active().unwrap().history.entries().len(), count + 1);
    assert_eq!(step(&mut s, false)["stepped"], true);
    assert_eq!(text(&s, id), "Aक़");
    step(&mut s, false);
    assert_eq!(text(&s, id), "Aक");
    step(&mut s, true);
    assert_eq!(text(&s, id), "Aक़");
    step(&mut s, true);
    assert_eq!(text(&s, id), "Aक़🌿");
    assert!(s.undo());
    assert_eq!(text(&s, id), "A");
    assert!(s.redo());
    assert_eq!(text(&s, id), "Aक़🌿");
    assert_eq!(step(&mut s, false)["stepped"], false);
}
#[test]
fn type_edit_steps_invalid_direction_wrong_session_and_new_branch_are_atomic() {
    let (mut s, id) = fixture();
    append(&mut s, id, "B");
    append(&mut s, id, "C");
    let journal = s.journal.clone();
    let rev = s.active().unwrap().revision;
    assert!(s.execute("type.editStep", json!({"session":"type-test","direction":42})).is_err());
    assert_eq!(s.execute("type.editStep", json!({"session":"type-other"})).unwrap()["stepped"], false);
    assert_eq!(s.active().unwrap().revision, rev);
    assert_eq!(s.journal, journal);
    step(&mut s, false);
    append(&mut s, id, "D");
    assert_eq!(text(&s, id), "ABD");
    assert_eq!(step(&mut s, true)["stepped"], false);
}
#[test]
fn type_edit_steps_same_session_key_across_documents_keeps_exact_journal_order_in_both_redo_orders() {
    for reverse in [false, true] {
        let (mut s, a) = fixture();
        append(&mut s, a, "1");
        append(&mut s, a, "2");
        s.execute("file.new", json!({"width":64,"height":48})).unwrap();
        let b = s.execute("type.create", json!({"text":"Z","size":12})).unwrap()["layer"].as_u64().unwrap();
        append(&mut s, b, "3");
        append(&mut s, b, "4");
        s.set_active(0);
        append(&mut s, a, "5");
        let journal = s.journal.clone();
        step(&mut s, false);
        s.set_active(1);
        step(&mut s, false);
        assert_eq!(text(&s, b), "Z3");
        for index in if reverse { [1, 0] } else { [0, 1] } {
            s.set_active(index);
            step(&mut s, true);
        }
        assert_eq!(s.journal, journal);
        s.set_active(0);
        assert_eq!(text(&s, a), "A125");
        s.set_active(1);
        assert_eq!(text(&s, b), "Z34");
    }
}
#[test]
fn type_edit_steps_local_steps_preserve_renamed_document_and_release_on_finish_or_purge() {
    let (mut s, id) = fixture();
    append(&mut s, id, "B");
    append(&mut s, id, "C");
    std::sync::Arc::make_mut(&mut s.active_mut().unwrap().doc).name = "Saved.ignr".into();
    step(&mut s, false);
    assert_eq!(s.active().unwrap().doc.name, "Saved.ignr");
    let doc = s.active().unwrap().doc.id;
    imagenor_engine::type_edit_steps::finish_session(&mut s, doc, "type-other");
    assert_eq!(step(&mut s, true)["stepped"], true);
    imagenor_engine::type_edit_steps::finish_session(&mut s, doc, "type-test");
    assert_eq!(step(&mut s, false)["stepped"], false);
    append(&mut s, id, "D");
    append(&mut s, id, "E");
    s.execute("edit.purge.undo", json!({})).unwrap();
    assert_eq!(step(&mut s, false)["stepped"], false);
}
#[test]
fn type_edit_steps_intermediate_native_cmyk_style_is_restored_without_rgb_conversion() {
    let (mut s, id) = fixture();
    append(&mut s, id, "B");
    let style = imagenor_doc::text::CharStyle {
        color: imagenor_color::Color { mode: imagenor_color::ColorMode::Cmyk, c: [0.8, 0.2, 0.1, 0.05], alpha: 0.6 },
        language: Some("hi-IN".into()),
        ..Default::default()
    };
    s.execute("type.edit", json!({"layer":id,"runs":[{"start":0,"end":2,"characterStyle":style}],"coalesce":"type-test"})).unwrap();
    step(&mut s, false);
    step(&mut s, true);
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content else { panic!("type") };
    assert_eq!(t.char_runs()[0].style.color, style.color);
    assert_eq!(t.char_runs()[0].style.language, style.language);
}
#[test]
fn type_edit_steps_count_and_pixel_budget_trim_intermediate_states() {
    let (mut s, id) = fixture();
    s.active_mut().unwrap().history.max_states = 3;
    for _ in 0..8 {
        append(&mut s, id, "B");
    }
    let st = s.active().unwrap();
    let (back, forward) = st.type_steps.available("type-test", st.coalesce.as_deref());
    assert!(back + forward <= 3);
    s.active_mut().unwrap().history.max_bytes = 1;
    append(&mut s, id, "C");
    assert_eq!(step(&mut s, false)["stepped"], false);
    assert!(text(&s, id).ends_with('C'));
}
#[test]
fn type_edit_steps_action_recording_boundary_clears_old_steps_and_records_only_retained_edits() {
    let (mut s, id) = fixture();
    append(&mut s, id, "B");
    append(&mut s, id, "C");
    s.execute("actions.record", json!({"name":"Typing"})).unwrap();
    assert_eq!(step(&mut s, false)["stepped"], false);
    append(&mut s, id, "D");
    append(&mut s, id, "E");
    step(&mut s, false);
    s.execute("actions.stop", json!({})).unwrap();
    let action = s.actions.list.iter().find(|a| a.name == "Typing").unwrap();
    assert!(action.steps.iter().any(|(id, p)| id == "type.edit" && p["replace"]["text"] == "D"));
    assert!(!action.steps.iter().any(|(_, p)| p["replace"]["text"] == "E"));
    assert_eq!(step(&mut s, true)["stepped"], false);
}
#[test]
fn type_edit_steps_nonhistory_journal_entries_between_type_edits_survive_local_steps() {
    let (mut s, id) = fixture();
    append(&mut s, id, "B");
    append(&mut s, id, "C");
    s.execute("layer.select", json!({"layer":id,"mode":"replace"})).unwrap();
    let journal = s.journal.clone();
    step(&mut s, false);
    assert_eq!(text(&s, id), "AB");
    assert!(s.journal.iter().any(|(cmd, _)| cmd == "layer.select"));
    step(&mut s, true);
    assert_eq!(s.journal, journal);
}
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn type_edit_steps_busy_document_is_refused_without_changing_text_or_journal() {
    let (mut s, id) = fixture();
    append(&mut s, id, "B");
    append(&mut s, id, "C");
    let journal = s.journal.clone();
    let job = s.start_job("test.typing-lock", json!({}), "Test lock", true, |_| Ok(()), |_, ()| Ok(json!({}))).unwrap();
    assert!(s.execute("type.editStep", json!({"session":"type-test"})).is_err());
    assert_eq!(text(&s, id), "ABC");
    assert_eq!(s.journal, journal);
    if let imagenor_engine::jobs::Started::Job(id) = job {
        s.wait_job(id).unwrap();
    } else {
        panic!("native test job should be asynchronous")
    }
    assert_eq!(step(&mut s, false)["stepped"], true);
    assert_eq!(text(&s, id), "AB");
}
