use super::*;

fn voice_draw_commands(state: &State, area: Rect) -> Vec<DrawCmd> {
    let layout = layout(state, area);
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        state,
        &layout,
        false,
        theme::tokens().palette(false),
    );
    list.cmds().to_vec()
}

fn recording_state(phase: u8, reduce_motion: bool) -> State {
    State {
        voice_enabled: true,
        voice_recording: true,
        voice_status: "录音中".into(),
        voice_animation_phase: phase,
        voice_reduce_motion: reduce_motion,
        starter_prompts: Vec::new(),
        ..Default::default()
    }
}

#[test]
fn voice_feedback_uses_composer_status_strip_without_chat_operation_errors() {
    let area = Rect::from_size(0.0, 0.0, 220.0, 640.0);
    let recording_status = "正在录音（最多 2 分钟），停止后转写";
    let recording = State {
        voice_enabled: true,
        voice_recording: true,
        voice_status: recording_status.into(),
        hover_hit: Some(Hit::VoiceInput),
        ..Default::default()
    };
    let recording_layout = layout(&recording, area);
    let composer = recording_layout.composer_rect.unwrap();
    let status_top = composer.top - 20.0;
    assert!(recording_layout.messages_rect.bottom <= status_top);
    assert_eq!(
        recording_layout.messages_rect.bottom,
        composer.top - 32.0,
        "the existing status strip is reserved above the composer"
    );

    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &recording,
        &recording_layout,
        false,
        theme::tokens().palette(false),
    );
    let drawn = texts(&list);
    let visible_status = drawn
        .iter()
        .find(|text| text.starts_with("录音中"))
        .expect("recording status is visible above the composer");
    assert!(!visible_status.contains('\n'));
    assert_eq!(visible_status.as_str(), "录音中 · 点击发送");
    assert!(drawn.iter().any(|text| text == "停止并发送（F8）"));
    assert!(list.finish().is_ok());

    let long_status_text = "语音转写失败：本地模型启动异常，请检查设置并重试；".repeat(4);
    let long_status = State {
        voice_status: long_status_text.clone(),
        ..Default::default()
    };
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &long_status,
        &layout(&long_status, area),
        false,
        theme::tokens().palette(false),
    );
    let drawn = texts(&list);
    let visible_status = drawn
        .iter()
        .find(|text| text.starts_with("语音转写失败"))
        .expect("long voice errors stay visible on one truncated line");
    assert!(!visible_status.contains('\n'));
    assert!(visible_status.len() < long_status_text.len());

    let transcribing = State {
        voice_enabled: true,
        voice_busy: true,
        ..Default::default()
    };
    let transcribing_layout = layout(&transcribing, area);
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &transcribing,
        &transcribing_layout,
        false,
        theme::tokens().palette(false),
    );
    assert!(texts(&list).iter().any(|text| text == "正在转写…"));

    let with_chat_error = State {
        error: "聊天连接失败".into(),
        voice_status: "语音转写失败：无法初始化本地模型".into(),
        ..transcribing
    };
    let error_layout = layout(&with_chat_error, area);
    let mut list = DrawList::new();
    paint(
        &mut list,
        area,
        &with_chat_error,
        &error_layout,
        false,
        theme::tokens().palette(false),
    );
    let drawn = texts(&list);
    assert!(!drawn.iter().any(|text| text == "聊天连接失败"));
    assert!(drawn.iter().any(|text| text.starts_with("语音转写失败")));
}

#[test]
fn recording_pulse_uses_phase_only_when_motion_is_allowed_and_recording() {
    let area = Rect::from_size(0.0, 0.0, 220.0, 640.0);
    let phase_zero = recording_state(0, false);
    let phase_eight = recording_state(8, false);
    assert_ne!(
        voice_draw_commands(&phase_zero, area),
        voice_draw_commands(&phase_eight, area),
        "the recording cue should breathe through its discrete timer phases"
    );

    let reduced_zero = recording_state(0, true);
    let reduced_eight = recording_state(8, true);
    assert_eq!(
        voice_draw_commands(&reduced_zero, area),
        voice_draw_commands(&reduced_eight, area),
        "reduced motion keeps a static recording indicator"
    );

    let idle_zero = State {
        voice_enabled: true,
        voice_animation_phase: 0,
        starter_prompts: Vec::new(),
        ..Default::default()
    };
    let idle_eight = State {
        voice_enabled: true,
        voice_animation_phase: 8,
        starter_prompts: Vec::new(),
        ..Default::default()
    };
    assert_eq!(
        voice_draw_commands(&idle_zero, area),
        voice_draw_commands(&idle_eight, area),
        "idle microphone rendering ignores the recording phase"
    );
    assert_eq!(
        layout(&idle_zero, area).rect_of(Hit::VoiceInput),
        layout(&idle_eight, area).rect_of(Hit::VoiceInput),
        "animation never moves the button hit target"
    );
}

#[test]
fn composer_send_action_is_available_for_recording_and_disabled_while_transcribing() {
    let area = Rect::from_size(0.0, 0.0, 220.0, 640.0);
    let is_send_faded = |state: &State| {
        let layout = layout(state, area);
        let send = layout.rect_of(Hit::Send).unwrap();
        voice_draw_commands(state, area).iter().any(|command| {
            matches!(
                command,
                DrawCmd::BeginOpacity { rect, opacity }
                    if *rect == send && *opacity == 0.45
            )
        })
    };

    let recording = State {
        voice_recording: true,
        ..Default::default()
    };
    assert!(!is_send_faded(&recording));

    let transcribing = State {
        voice_busy: true,
        ..Default::default()
    };
    assert!(is_send_faded(&transcribing));
}
