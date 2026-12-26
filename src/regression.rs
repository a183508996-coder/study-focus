use crate::{
    bridge::Bridge,
    materials,
    study::{self, Action, Phase, Profile, Session, State, Theme},
};
use anyhow::Result;
use image::{Rgba, RgbaImage};
use serde_json::json;
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
};

const TEST_PASSWORD: &str = "synthetic-password-123";

fn plan() -> Profile {
    Profile {
        lesson_minutes: 1,
        break_minutes: 1,
        lesson_count: 2,
        ..Default::default()
    }
}

#[test]
fn strict_actions_require_password_after_reopening() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let current = temp.path().join("current.json");
    let legacy = temp.path().join("legacy.json");
    let session = Session::new(plan(), Some(TEST_PASSWORD))?;
    let state = State {
        theme: Theme::Dark,
        session: Some(session),
        ..Default::default()
    };
    study::save_json(&current, &state)?;
    let bytes = fs::read_to_string(&current)?;
    assert!(bytes.contains("$argon2id$"));
    assert!(!bytes.contains(TEST_PASSWORD));
    let loaded = State::load(&current, &legacy)?;
    assert_eq!(loaded.theme, Theme::Dark);
    let mut session = loaded.session.unwrap();
    for action in [Action::Pause, Action::Stop, Action::Exit] {
        assert!(session.authorize(action, None).is_err());
        assert!(session.authorize(action, Some("invalid-password")).is_err());
        assert!(session.authorize(action, Some(TEST_PASSWORD)).is_ok());
    }
    session.paused = true;
    assert!(session.authorize(Action::Pause, None).is_ok());
    assert!(session.authorize(Action::Stop, None).is_err());
    assert!(session.authorize(Action::Exit, None).is_err());
    assert!(!session.active());
    Ok(())
}

#[test]
fn gentle_pause_rest_and_completion_keep_correct_totals() -> Result<()> {
    let mut session = Session::new(plan(), None)?;
    assert!(session.authorize(Action::Pause, None).is_ok());
    assert!(!session.advance(60.0));
    assert_eq!(session.phase, Phase::Rest);
    assert!(!session.active());
    session.paused = true;
    assert!(!session.advance(20.0));
    assert_eq!(session.remaining, 60.0);
    session.paused = false;
    assert!(!session.advance(17.0));
    session.skip_rest();
    assert!(session.advance(75.0));
    assert_eq!(session.record.focus_seconds, 120.0);
    assert_eq!(session.record.break_seconds, 17.0);
    assert_eq!(session.record.completed_lessons, 2);
    Ok(())
}

#[test]
fn legacy_data_is_read_without_modifying_original() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let old = temp.path().join("study-data-v2.json");
    let new = temp.path().join("study-data-rust-v3.json");
    let profile = plan();
    let record = Session::new(profile.clone(), None)?.record;
    let bytes = serde_json::to_vec(&json!({
        "Version":2, "Profiles":[profile], "SelectedProfileId":profile.id,
        "History":[record], "ShowFloating":true,"FloatingTopmost":false
    }))?;
    fs::write(&old, &bytes)?;
    let mut state = State::load(&new, &old)?;
    assert_eq!(state.profiles[0].id, profile.id);
    assert_eq!(state.history[0].status, "Interrupted");
    assert_eq!(state.theme, Theme::System);
    state.theme = Theme::Light;
    study::save_json(&new, &state)?;
    assert_eq!(fs::read(old)?, bytes);
    assert_eq!(State::load(&new, &new)?.theme, Theme::Light);
    Ok(())
}

#[test]
fn corrupt_file_never_replaces_healthy_backup() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("data.json");
    let backup = path.with_extension("json.bak");
    let state = State::default();
    study::save_json(&path, &state)?;
    study::save_json(&path, &state)?;
    let previous = fs::read(&backup)?;
    fs::write(&path, b"corrupt")?;
    let recovered = State::load(&path, &path)?;
    assert_eq!(recovered.selected_profile_id, state.selected_profile_id);
    study::save_json(&path, &recovered)?;
    assert_eq!(fs::read(&backup)?, previous);
    fs::write(&path, b"corrupt again")?;
    fs::write(&backup, b"corrupt backup")?;
    assert!(State::load(&path, &path).is_err());
    Ok(())
}

#[test]
fn website_preflight_preserves_rule_boundaries() {
    let rules = vec![
        "example.test".into(),
        "https://school.test/lesson?id=1".into(),
    ];
    for allowed in [
        "https://www.example.test/",
        "https://school.test/lesson?id=1#section",
        "chrome://extensions/",
    ] {
        assert!(study::allowed_site(allowed, &rules), "{allowed}");
    }
    for forbidden in [
        "https://example.test.evil.test/",
        "https://example.test@evil.test/",
        "https://school.test/lesson?id=11",
        "http://school.test/lesson?id=1",
    ] {
        assert!(!study::allowed_site(forbidden, &rules), "{forbidden}");
    }
    assert!(study::normalize_site("https://name:password@example.test/").is_err());
}

#[test]
fn bridge_checks_origin_and_token_and_matches_extension_schema() -> Result<()> {
    let reservation = TcpListener::bind(("127.0.0.1", 0))?;
    let port = reservation.local_addr()?.port();
    drop(reservation);
    let bridge = Bridge::bind(port, "synthetic-token".into())?;
    bridge.publish(json!({"active":true,"phase":"study","rules":["example.test"]}));
    let request = |header: &str| -> Result<String> {
        let mut stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
        write!(
            stream,
            "GET /v1/state?browser=msedge HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{header}\r\n"
        )?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        Ok(response)
    };
    assert!(request("")?.starts_with("HTTP/1.1 401"));
    assert!(request("Origin: https://example.test\r\n")?.starts_with("HTTP/1.1 403"));
    let response = request(
        "Authorization: Bearer synthetic-token\r\nOrigin: chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n",
    )?;
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.contains("\"phase\":\"study\""));
    assert!(bridge.connected("msedge"));
    Ok(())
}

fn export_sample(folder: &std::path::Path, pdf: bool) -> Result<()> {
    fs::create_dir_all(folder.join("images"))?;
    let profile = plan();
    let picture = RgbaImage::from_pixel(240, 1200, Rgba([30, 120, 160, 255]));
    let mut note = materials::Note::new(&profile, None);
    note.title = "测试长截图".into();
    note.body = "学习笔记 <保留原文>\n第二段测试".into();
    note.tags = vec!["练习".into()];
    note.source_url = "https://example.test/course?q=1&v=2".into();
    note.image_file = Some(materials::persist_image(folder, &picture)?);
    assert!(note.matches("长截图 练习", std::slice::from_ref(&profile)));
    let mut deleted = note.clone();
    deleted.id = study::id();
    deleted.title = "回收站资料".into();
    deleted.is_deleted = true;
    let output = folder.join(if pdf { "sample.pdf" } else { "sample.docx" });
    materials::export(vec![note, deleted], &[profile], folder, &output, pdf)?;
    let bytes = fs::read(&output)?;
    assert!(bytes.starts_with(if pdf { b"%PDF-" } else { b"PK" }));
    if !pdf {
        let doc = docx_rs::read_docx(&bytes)?;
        let json = doc.json();
        assert!(json.contains("学习笔记"));
        assert!(json.contains("第二段测试"));
        assert!(!json.contains("回收站资料"));
    }
    Ok(())
}

#[test]
fn word_exports_readable_content_and_embedded_screenshot() -> Result<()> {
    let temp = tempfile::tempdir()?;
    export_sample(temp.path(), false)
}

#[test]
#[ignore = "requires Microsoft Edge and a Windows desktop"]
fn native_pdf_export() -> Result<()> {
    if let Some(folder) = std::env::var_os("STUDY_FOCUS_TEST_EXPORT") {
        let folder = PathBuf::from(folder);
        export_sample(&folder, false)?;
        export_sample(&folder, true)
    } else {
        let temp = tempfile::tempdir()?;
        export_sample(temp.path(), true)
    }
}

#[test]
fn screenshot_titles_survive_migration_and_export_in_order() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let folder = temp.path();
    fs::create_dir_all(folder.join("images"))?;
    let profile = plan();
    let mut shots = Vec::new();
    for (i, (title, body)) in [
        ("增长率", "第二张备注"),
        ("其他标题", "其他备注"),
        ("增长率", "第一张备注"),
        ("增长率", "已删除备注"),
        ("增长率", "独立笔记"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut note = materials::Note::new(&profile, None);
        note.title = title.into();
        note.body = body.into();
        note.is_deleted = i == 3;
        note.created_at -= chrono::Duration::days(i as i64);
        if i != 4 {
            let image = RgbaImage::from_pixel(320, 150, Rgba([40, 100 + i as u8 * 30, 140, 255]));
            note.image_file = Some(materials::persist_image(folder, &image)?);
        }
        shots.push(note);
    }
    fs::write(
        folder.join("materials-v1.json"),
        serde_json::to_vec(&json!({"Version":1,"Notes":shots}))?,
    )?;
    let mut library = materials::Library::load(folder)?;
    assert_eq!(library.titles.len(), 2);
    assert_eq!(library.current_title, "增长率");
    library.titles.insert("增长率".into(), "章节总结".into());
    assert_eq!(library.album_indices("增长率", false), [2, 0]);
    library.move_shot(0, 2);
    assert_eq!(library.album_indices("增长率", false), [0, 2]);
    library.move_shot(0, 2);
    assert_eq!(library.album_indices("增长率", false), [2, 0]);
    library.move_shot(2, 0);
    assert_eq!(library.album_indices("其他标题", false), [1]);
    library.notes[0].is_deleted = true;
    assert_eq!(library.album_indices("增长率", false), [2]);
    library.save(folder)?;
    let mut library = materials::Library::load(folder)?;
    library.notes[0].is_deleted = false;
    library.save(folder)?;
    let library = materials::Library::load(folder)?;
    for (scope, total) in [(Some("增长率"), 2), (None, 3)] {
        assert_eq!(library.shots(scope).count(), total);
        let output = folder.join("grouped.docx");
        library.export_titles(scope, folder, &output, false)?;
        let doc = docx_rs::read_docx(&fs::read(&output)?)?.json();
        assert!(doc.find("章节总结").unwrap() < doc.find("第二张备注").unwrap());
        assert!(doc.find("第二张备注").unwrap() < doc.find("第一张备注").unwrap());
        assert_eq!(doc.contains("其他备注"), scope.is_none());
        assert!(!doc.contains("已删除备注") && doc.contains("独立笔记"));
        if let Some(dir) = std::env::var_os("STUDY_FOCUS_TEST_EXPORT") {
            let dir = PathBuf::from(dir);
            fs::create_dir_all(&dir)?;
            let name = if scope.is_some() { "single" } else { "all" };
            fs::copy(output, dir.join(format!("{name}.docx")))?;
            library.export_titles(scope, folder, &dir.join(format!("{name}.pdf")), true)?;
        }
    }
    Ok(())
}

#[test]
fn reminder_preferences_round_trip_and_upgrade() -> Result<()> {
    use crate::sound::Tone;
    let mut old = serde_json::to_value(plan())?;
    let fields = old.as_object_mut().unwrap();
    fields.remove("Tone");
    fields.remove("Volume");
    fields.insert("Sound".into(), json!(false));
    let mut profile: Profile = serde_json::from_value(old)?;
    assert!(!profile.sound);
    assert_eq!((profile.tone, profile.volume), (Tone::Bell, 65));
    profile.sound = true;
    profile.tone = Tone::Water;
    profile.volume = 24;
    let restored: Profile = serde_json::from_slice(&serde_json::to_vec(&profile)?)?;
    assert!(restored.sound);
    assert_eq!((restored.tone, restored.volume), (Tone::Water, 24));
    Ok(())
}

#[test]
fn open_ended_keeps_focus_without_break_or_deadline() -> Result<()> {
    let p = Profile {
        open_ended: true,
        ..plan()
    };
    let mut s = Session::new(p, Some(TEST_PASSWORD))?;
    assert!(!s.advance(86401.25));
    assert_eq!(s.clock(), 86401.);
    assert_eq!(s.phase, Phase::Study);
    assert!(s.active());
    assert!(s.authorize(Action::Stop, None).is_err());
    s.paused = true;
    s.advance(60.);
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("state.json");
    let mut state = State {
        session: Some(s),
        ..State::default()
    };
    state.app_notes.insert("sample.exe".into(), "上课".into());
    study::save_json(&file, &state)?;
    let mut back = State::load(&file, &file)?;
    assert_eq!(back.app_notes["sample.exe"], "上课");
    let s = back.session.as_mut().unwrap();
    assert!(s.paused);
    assert_eq!(s.clock(), 86401.);
    s.paused = false;
    s.advance(18.75);
    s.authorize(Action::Stop, Some(TEST_PASSWORD))?;
    back.finish("Completed");
    assert_eq!(back.history[0].focus_seconds, 86420.);
    assert_eq!(back.history[0].planned_lessons, 0);
    assert_eq!(back.history[0].break_seconds, 0.);
    Ok(())
}

#[test]
fn title_trash_preserves_topics_and_prior_deletions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut lib = materials::Library::load(dir)?;
    for (i, t) in ["经济学", "经济学", "英语", "经济学"].iter().enumerate() {
        let mut n = materials::Note::new(&plan(), None);
        n.title = t.to_string();
        n.topic = "重点".to_string();
        n.is_deleted = i == 3;
        n.body = format!("demo{i}");
        lib.register(&n);
        lib.notes.push(n);
    }
    lib.titles.insert("经济学".into(), "总结".into());
    lib.current_title = "经济学".into();
    lib.trash_title("经济学");
    lib.save(dir)?;
    let mut lib = materials::Library::load(dir)?;
    assert_eq!(lib.current_title, "英语");
    assert_eq!(lib.removed[0].ids.len(), 2);
    lib.titles.insert("经济学".into(), "新标题".into());
    lib.restore_title(0);
    lib.save(dir)?;
    let lib = materials::Library::load(dir)?;
    assert_eq!(lib.titles[&lib.current_title], "总结");
    assert_eq!(lib.titles["经济学"], "新标题");
    assert_eq!(lib.topics[&lib.current_title], ["重点"]);
    assert!(lib.notes[3].is_deleted);
    assert!(!lib.notes[1].is_deleted);
    assert_eq!(lib.notes[1].title, lib.current_title);
    assert!(crate::platform::app_description("node.exe").contains("JavaScript"));
    Ok(())
}

#[test]
fn upgrade_backup_is_immutable() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::create_dir_all(root.join("materials/images"))?;
    fs::write(root.join("materials/images/shot.png"), b"demo")?;
    fs::write(root.join("study-data-rust-v3.json"), b"original")?;
    study::snapshot_legacy(root)?;
    fs::write(root.join("study-data-rust-v3.json"), b"new")?;
    study::snapshot_legacy(root)?;
    let snapshot = root.join("before-0.7.0");
    assert_eq!(
        fs::read(snapshot.join("study-data-rust-v3.json"))?,
        b"original"
    );
    assert_eq!(
        fs::read(snapshot.join("materials/images/shot.png"))?,
        b"demo"
    );
    Ok(())
}

#[test]
#[ignore = "Use an explicit local data directory to verify migration without changing it"]
fn isolated_upgrade_round_trip() -> Result<()> {
    let Some(root) = std::env::var_os("SF_VERIFY_SOURCE").map(PathBuf::from) else {
        return Ok(());
    };
    let tmp = tempfile::tempdir()?;
    let target = tmp.path();
    let data = target.join("study-data-rust-v3.json");
    let dir = target.join("materials");
    fs::create_dir_all(dir.join("images"))?;
    fs::copy(root.join("study-data-rust-v3.json"), &data)?;
    fs::copy(
        root.join("materials/materials-v1.json"),
        dir.join("materials-v1.json"),
    )?;
    for f in fs::read_dir(root.join("materials/images"))? {
        let f = f?;
        if f.file_type()?.is_file() {
            fs::copy(f.path(), dir.join("images").join(f.file_name()))?;
        }
    }
    study::snapshot_legacy(target)?;
    let before = State::load(&data, &data)?;
    let old = materials::Library::load(&dir)?;
    study::save_json(&data, &before)?;
    old.save(&dir)?;
    let after = State::load(&data, &data)?;
    let new = materials::Library::load(&dir)?;
    assert!(serde_json::to_value(&before)? == serde_json::to_value(&after)?);
    assert!(serde_json::to_value(&old)? == serde_json::to_value(&new)?);
    let mut decoded = 0;
    for n in &new.notes {
        if let Some(bytes) = n.image(&dir)? {
            materials::decode_image(&bytes)?;
            decoded += 1;
        }
    }
    println!(
        "Verified {} history records, {} presets, {} library entries and {} images",
        before.history.len(),
        before.profiles.len(),
        new.notes.len(),
        decoded
    );
    Ok(())
}
