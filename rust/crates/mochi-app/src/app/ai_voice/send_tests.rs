//! 点击录音再点击发送完整语音路径的离线测试。
use super::*;
use std::sync::mpsc;

fn app() -> (crate::test_support::SettingsFixture, App) {
    let fixture = crate::test_support::SettingsFixture::new();
    let app = App::with_settings(fixture.service()).unwrap();
    (fixture, app)
}

fn queue_transcription(app: &mut App, result: std::result::Result<&str, &str>) {
    let (tx, rx) = mpsc::channel();
    app.ai.voice.transcription = Some(rx);
    tx.send(result.map(str::to_owned).map_err(str::to_owned))
        .unwrap();
}

fn capture_send_context(app: &mut App) {
    app.ai.voice.pending_send = Some(app.voice_send_context());
}

#[test]
fn ongoing_input_does_not_keep_postponing_the_voice_animation_timer() {
    let (_fixture, mut app) = app();
    app.ai_activate_surface(super::super::ai_surfaces::Surface::Companion);
    let (_sender, receiver) = mpsc::channel();
    app.ai.voice.transcription = Some(receiver);
    let voice_timer = (platform::TIMER_AI_VOICE, 100);

    assert!(app.take_timer_requests().contains(&voice_timer));
    assert!(!app.take_timer_requests().contains(&voice_timer));
    app.on_timer(HWND::default(), platform::TIMER_AI_VOICE);
    assert!(app.take_timer_requests().contains(&voice_timer));
}

#[test]
fn second_click_stops_recording_and_arms_only_its_original_destination() {
    for switched_session in [false, true] {
        let (_fixture, mut app) = app();
        app.settings.set("app.ai.voice.enabled", "true");
        app.ai.panel.input.set_text("已有草稿");
        let (_sender, receiver) = mpsc::channel();
        app.ai.voice.capture = Some(RecorderTask {
            stop: Arc::new(EventHandle::create(true).unwrap()),
            cancel: Arc::new(EventHandle::create(true).unwrap()),
            rx: receiver,
            join: None,
        });
        app.ai.voice.backend = Some(TranscriptionBackend::Cloud {
            url: "https://speech.example.test/v1".into(),
            model: "whisper-1".into(),
            api_key: "test-key".into(),
        });
        app.ai.voice.recording_destination = Some(app.voice_destination());
        app.ai.panel.voice_recording = true;
        if switched_session {
            app.ai.panel.active = Some(mochi_core::ai::session::AiConversation {
                id: "different-session".into(),
                ..Default::default()
            });
        }

        app.toggle_voice_input();

        assert!(!app.ai.panel.voice_recording);
        assert!(app.ai.panel.voice_busy);
        assert_eq!(app.ai.voice.pending_send.is_some(), !switched_session);
        assert!(!app.ai.voice.ready_to_send);
        assert_eq!(app.ai.panel.input.text(), "已有草稿");
        // A second stop click while the recorder drains cannot start another capture.
        app.toggle_voice_input();
        assert!(!app.ai.panel.voice_recording);
        assert!(app.ai.voice.transcription.is_none());
        assert_eq!(app.ai.voice.pending_send.is_some(), !switched_session);
    }
}

#[test]
fn unchanged_context_appends_transcription_and_keeps_pending_attachments() {
    let (_fixture, mut app) = app();
    app.ai.panel.input.set_text("请整理一下：");
    app.ai.panel.pending_files = vec![std::path::PathBuf::from("notes.md")];
    app.ai.panel.pending_images = vec!["image-ref".into()];
    app.ai.panel.pending_selections = vec![serde_json::json!({"text":"selected text"})];
    capture_send_context(&mut app);
    queue_transcription(&mut app, Ok("会议结论"));

    app.poll_voice_input();

    assert_eq!(app.ai.panel.input.text(), "请整理一下：\n会议结论");
    assert_eq!(
        app.ai.panel.pending_files,
        vec![std::path::PathBuf::from("notes.md")]
    );
    assert_eq!(app.ai.panel.pending_images, vec!["image-ref"]);
    assert_eq!(
        app.ai.panel.pending_selections,
        vec![serde_json::json!({"text":"selected text"})]
    );
    assert!(app.ai.voice.ready_to_send);
    assert!(app.ai.voice.pending_send.is_none());
}

#[test]
fn edited_draft_declines_auto_send_but_still_appends_the_transcription() {
    let (_fixture, mut app) = app();
    app.ai.panel.input.set_text("原草稿");
    capture_send_context(&mut app);
    app.ai.panel.input.set_text("用户刚修改的草稿");
    queue_transcription(&mut app, Ok("新语音"));

    app.poll_voice_input();

    assert_eq!(app.ai.panel.input.text(), "用户刚修改的草稿\n新语音");
    assert!(!app.ai.voice.ready_to_send);
    assert!(app.ai.voice.pending_send.is_none());
}

#[test]
fn changed_conversation_destination_declines_auto_send() {
    let (_fixture, mut app) = app();
    app.ai.panel.active = Some(mochi_core::ai::session::AiConversation {
        id: "recording-session".into(),
        ..Default::default()
    });
    capture_send_context(&mut app);
    app.ai.panel.active.as_mut().unwrap().id = "current-session".into();
    queue_transcription(&mut app, Ok("口述内容"));

    app.poll_voice_input();

    assert_eq!(app.ai.panel.input.text(), "口述内容");
    assert!(!app.ai.voice.ready_to_send);
    assert!(app.ai.voice.pending_send.is_none());
}

#[test]
fn ime_composition_holds_transcription_then_requires_review_after_commit() {
    let (_fixture, mut app) = app();
    app.ai.panel.input.set_text("draft");
    capture_send_context(&mut app);
    app.ai.panel.input.buffer.set_composition("pinyin", 6);
    queue_transcription(&mut app, Ok("识别结果"));

    app.poll_voice_input();

    assert_eq!(app.ai.panel.input.text(), "draft");
    assert!(app.ai.panel.input.buffer.composition().is_some());
    assert_eq!(app.ai.voice.pending_text.len(), 1);
    assert!(!app.ai.voice.ready_to_send);
    assert!(app.ai.voice.pending_send.is_some());

    app.ai.panel.input.buffer.commit_composition("拼音");
    app.poll_voice_input();

    assert_eq!(app.ai.panel.input.text(), "draft拼音\n识别结果");
    assert!(!app.ai.voice.ready_to_send);
    assert!(app.ai.voice.pending_send.is_none());
}

#[test]
fn empty_or_failed_transcription_discards_the_send_intent() {
    for result in [Ok("  "), Err("offline failure")] {
        let (_fixture, mut app) = app();
        app.ai.panel.input.set_text("keep this draft");
        capture_send_context(&mut app);
        queue_transcription(&mut app, result);

        app.poll_voice_input();

        assert_eq!(app.ai.panel.input.text(), "keep this draft");
        assert!(!app.ai.voice.ready_to_send);
        assert!(app.ai.voice.pending_send.is_none());
        assert!(app.ai.voice.pending_text.is_empty());
    }
}

#[test]
fn cancellation_clears_any_pending_auto_send() {
    let (_fixture, mut app) = app();
    capture_send_context(&mut app);
    app.ai.voice.ready_to_send = true;

    app.cancel_voice_input();

    assert!(!app.ai.voice.ready_to_send);
    assert!(app.ai.voice.pending_send.is_none());
}

#[test]
fn streaming_dispatch_consumes_send_once_and_preserves_the_draft() {
    let (_fixture, mut app) = app();
    app.ai.panel.input.set_text("保留草稿");
    app.ai.panel.streaming = Some(assistant::Streaming::default());
    app.ai.voice.ready_to_send = true;

    app.dispatch_pending_voice_send(HWND::default());

    assert_eq!(app.ai.panel.input.text(), "保留草稿");
    assert!(!app.ai.voice.ready_to_send);
    assert!(app.ai.panel.voice_status.contains("当前任务结束后可发送"));
    let status = app.ai.panel.voice_status.clone();
    app.dispatch_pending_voice_send(HWND::default());
    assert_eq!(app.ai.panel.voice_status, status);
    assert_eq!(app.ai.panel.input.text(), "保留草稿");
}

#[test]
fn recognized_slash_voice_text_is_sent_as_content_without_starting_capture() {
    let (_fixture, mut app) = app();
    app.ai.panel.input.set_text("/voice");

    app.ai_send_transcription(HWND::default());

    assert_eq!(app.ai.panel.input.text(), "/voice");
    assert!(app.ai.voice.capture.is_none());
    assert!(!app.ai.panel.voice_recording);
    assert!(app.ai.run.is_none());
}
