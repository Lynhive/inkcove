//! AI 助手输入框内的紧凑型语音录音与转写状态反馈绘制。
use super::*;

pub(super) fn paint_controls(list: &mut DrawList, s: &State, lay: &Layout, p: &Palette) {
    if let Some(r) = lay.rect_of(Hit::VoiceInput) {
        let hovered = s.hover_hit == Some(Hit::VoiceInput);
        let active = s.voice_recording;
        let processing = s.voice_busy;
        let start = list.cmds().len();
        if active {
            list.rounded_rect(r, 7.0, theme::mix(p.danger, p.surface, 0.10));
        } else if hovered {
            list.hover_fill(r, 7.0, p);
        }
        if active || processing {
            paint_indicator(
                list,
                r.right - 7.0,
                r.top + 7.0,
                if active { p.danger } else { p.accent_text() },
                s.voice_animation_phase,
                s.voice_reduce_motion,
            );
        }
        list.icon_centered(
            r,
            if processing {
                Icon::LOADER2
            } else if active {
                Icon::SEND
            } else {
                Icon::MIC
            },
            15.0,
            if active {
                p.danger
            } else if processing {
                p.muted
            } else if hovered {
                p.foreground
            } else {
                p.muted
            },
        );
        if processing {
            list.fade_since(start, r, 0.45);
        }
    }
    if let Some(r) = lay.rect_of(Hit::VoiceCancel) {
        if s.hover_hit == Some(Hit::VoiceCancel) {
            list.hover_fill(r, 7.0, p);
        }
        list.text_aligned(
            r,
            tr("ui.common.cancel"),
            TextStyle::Caption,
            if s.hover_hit == Some(Hit::VoiceCancel) {
                p.foreground
            } else {
                p.muted
            },
            Align::Center,
        );
    }
}

pub(super) fn paint_status(list: &mut DrawList, s: &State, wrapper: Rect, p: &Palette) {
    let voice_status = if !s.voice_status.trim().is_empty() {
        Some(if s.voice_recording {
            tr("ui.assistant.voice.recording_send")
        } else {
            s.voice_status.as_str()
        })
    } else if s.voice_recording {
        Some(tr("ui.assistant.voice.recording"))
    } else if s.voice_busy {
        Some(tr("ui.assistant.voice.transcribing"))
    } else {
        None
    };
    let status = voice_status.map(|message| {
        (
            message,
            if s.voice_recording {
                p.danger
            } else {
                p.accent_text()
            },
        )
    });
    if let Some((message, color)) = status {
        let status_rect = Rect::new(
            wrapper.left + 2.0,
            wrapper.top - 20.0,
            wrapper.right - 2.0,
            wrapper.top,
        );
        let show_voice_indicator = s.voice_recording || s.voice_busy;
        if show_voice_indicator {
            paint_indicator(
                list,
                status_rect.left + 5.0,
                (status_rect.top + status_rect.bottom) / 2.0,
                if s.voice_recording {
                    p.danger
                } else {
                    p.accent_text()
                },
                s.voice_animation_phase,
                s.voice_reduce_motion,
            );
        }
        let text_rect = if show_voice_indicator {
            Rect::new(
                status_rect.left + 13.0,
                status_rect.top,
                status_rect.right,
                status_rect.bottom,
            )
        } else {
            status_rect
        };
        list.text(
            text_rect,
            context::single_line_preview(message, TextStyle::Caption, text_rect.width()),
            TextStyle::Caption,
            color,
        );
    }
}

/// A slow attention pulse reports recording/processing state without implying
/// that its rhythm represents microphone input levels.
fn paint_indicator(
    list: &mut DrawList,
    center_x: f32,
    center_y: f32,
    color: u32,
    phase: u8,
    reduce_motion: bool,
) {
    if !reduce_motion {
        let cycle = (phase % 16) as f32 / 16.0;
        let pulse = 0.5 - 0.5 * (cycle * std::f32::consts::TAU).cos();
        let size = 5.0 + pulse * 5.0;
        let ring = Rect::from_size(center_x - size / 2.0, center_y - size / 2.0, size, size);
        list.rounded_rect_alpha(ring, size / 2.0, color, 0.06 + (1.0 - pulse) * 0.18);
    }
    list.rounded_rect(
        Rect::from_size(center_x - 2.0, center_y - 2.0, 4.0, 4.0),
        2.0,
        color,
    );
}
