//! 整理工作流参数表单的字段、选项和值。
use super::painting::button;
use super::*;
use crate::ui::{
    draw::{DrawList, TextStyle},
    icons::Icon,
    text,
    theme::{self, Palette},
    widgets::FieldLook,
};
use serde_json::Value;

pub fn parameter_choices(path: &str) -> Vec<(&'static str, &'static str)> {
    match path {
        "/workflow/trigger/type" => vec![
            (
                "manual",
                mochi_i18n::text("ui.workflows.choice.manual_trigger"),
            ),
            ("daily", mochi_i18n::text("ui.workflows.choice.daily")),
            ("weekly", mochi_i18n::text("ui.workflows.choice.weekly")),
            (
                "interval",
                mochi_i18n::text("ui.workflows.choice.fixed_interval"),
            ),
        ],
        "/on_error" => vec![
            (
                "stop",
                mochi_i18n::text("ui.workflows.choice.stop_workflow"),
            ),
            (
                "continue",
                mochi_i18n::text("ui.workflows.choice.continue_workflow"),
            ),
        ],
        "/config/language" => vec![
            ("python", "Python"),
            ("powershell", "PowerShell"),
            ("cmd", "CMD"),
        ],
        "/config/operator" => vec![
            ("equals", mochi_i18n::text("ui.workflows.operator.equals")),
            (
                "not_equals",
                mochi_i18n::text("ui.workflows.operator.not_equals"),
            ),
            ("greater", mochi_i18n::text("ui.workflows.operator.greater")),
            ("less", mochi_i18n::text("ui.workflows.operator.less")),
            (
                "contains",
                mochi_i18n::text("ui.workflows.operator.contains"),
            ),
            ("exists", mochi_i18n::text("ui.workflows.operator.exists")),
            ("truthy", mochi_i18n::text("ui.workflows.operator.truthy")),
        ],
        "/config/method" => vec![("GET", "GET"), ("POST", "POST")],
        "/config/response_format" => vec![
            ("text", mochi_i18n::text("ui.workflows.value.text")),
            ("json", "JSON"),
        ],
        "/config/extract" => vec![
            ("text", mochi_i18n::text("ui.workflows.value.body_text")),
            ("raw", mochi_i18n::text("ui.workflows.value.raw_response")),
            ("json", "JSON"),
        ],
        _ => vec![],
    }
}
fn section(path: &str) -> &'static str {
    if path == "/label" {
        mochi_i18n::text("ui.workflows.form.basic_settings")
    } else if path.starts_with("/config/") || path.starts_with("/workflow/") {
        mochi_i18n::text("ui.workflows.form.node_parameters")
    } else if path.starts_with("/inputs/") {
        mochi_i18n::text("ui.workflows.form.input_variables")
    } else {
        mochi_i18n::text("ui.workflows.form.run_settings")
    }
}

fn caption(key: &str) -> &str {
    match key {
        "label" => mochi_i18n::text("ui.workflows.field.node_name"),
        "provider_id" => mochi_i18n::text("ui.workflows.field.provider"),
        "system" => "System Prompt",
        "prompt" => mochi_i18n::text("ui.workflows.field.prompt"),
        "language" => mochi_i18n::text("ui.workflows.field.script_language"),
        "code" => mochi_i18n::text("ui.workflows.field.code"),
        "summary" => mochi_i18n::text("ui.workflows.field.script_description"),
        "url" => mochi_i18n::text("ui.workflows.field.request_url"),
        "method" => mochi_i18n::text("ui.workflows.field.request_method"),
        "extract" => mochi_i18n::text("ui.workflows.field.extract_mode"),
        "path" => mochi_i18n::text("ui.workflows.field.file_path"),
        "content" => mochi_i18n::text("ui.workflows.field.content"),
        "left" => mochi_i18n::text("ui.workflows.field.left_variable"),
        "right" => mochi_i18n::text("ui.workflows.field.comparison_value"),
        "operator" => mochi_i18n::text("ui.workflows.field.condition_operator"),
        "result" => mochi_i18n::text("ui.workflows.field.output_result"),
        "enabled" => mochi_i18n::text("ui.workflows.field.enable_node"),
        "retries" => mochi_i18n::text("ui.workflows.field.retry_count"),
        "timeout_ms" => mochi_i18n::text("ui.workflows.field.timeout_ms"),
        "on_error" => mochi_i18n::text("ui.workflows.field.failure_policy"),
        "overwrite" => mochi_i18n::text("ui.workflows.field.overwrite_file"),
        "mark_unread" => mochi_i18n::text("ui.workflows.field.mark_document_unread"),
        "response_format" => mochi_i18n::text("ui.workflows.field.output_format"),
        "object" => mochi_i18n::text("ui.workflows.field.mochi_object_link"),
        "title" => mochi_i18n::text("ui.workflows.field.title"),
        "message" => mochi_i18n::text("ui.workflows.field.notification_message"),
        _ => key,
    }
}
pub fn fields(n: &Node) -> Vec<(String, String, Value)> {
    let mut rows = vec![(
        "/label".into(),
        mochi_i18n::text("ui.workflows.field.basic_node_name").into(),
        Value::String(n.label.clone()),
    )];
    for (section, object, label) in [
        (
            "config",
            &n.config,
            mochi_i18n::text("ui.workflows.field.parameters"),
        ),
        (
            "inputs",
            &n.inputs,
            mochi_i18n::text("ui.workflows.form.input_variables"),
        ),
    ] {
        if let Some(object) = object.as_object() {
            for (key, value) in object {
                rows.push((
                    format!("/{section}/{}", key.replace('~', "~0").replace('/', "~1")),
                    mochi_i18n::message(
                        "ui.workflows.form.field_label",
                        &[
                            ("section", label.to_owned()),
                            ("field", caption(key).to_owned()),
                        ],
                    ),
                    value.clone(),
                ));
            }
        }
    }
    if matches!(n.kind.as_str(), "file_write" | "document_append" | "script")
        && n.config.get("mark_unread").is_none()
    {
        rows.push((
            "/config/mark_unread".into(),
            mochi_i18n::text("ui.workflows.field.parameter_mark_unread").into(),
            Value::Bool(false),
        ));
    }
    rows.extend([
        (
            "/enabled".into(),
            mochi_i18n::text("ui.workflows.field.enable_node").into(),
            Value::Bool(n.enabled),
        ),
        (
            "/retries".into(),
            mochi_i18n::text("ui.workflows.field.retry_count").into(),
            Value::from(n.retries),
        ),
        (
            "/timeout_ms".into(),
            mochi_i18n::text("ui.workflows.field.timeout_ms").into(),
            Value::from(n.timeout_ms),
        ),
        (
            "/on_error".into(),
            caption("on_error").into(),
            Value::String(n.on_error.clone()),
        ),
    ]);
    rows
}
fn form_fields(s: &State, n: &Node) -> Vec<(String, String, Value)> {
    let mut rows = fields(n);
    if n.kind == "start" {
        if let Some(g) = &s.draft {
            let trigger = serde_json::to_value(&g.trigger).unwrap_or_default();
            let mut extra = vec![(
                "/workflow/trigger/type".into(),
                mochi_i18n::text("ui.workflows.field.trigger_type").into(),
                trigger["type"].clone(),
            )];
            for (key, label) in [
                ("time", mochi_i18n::text("ui.workflows.field.run_time")),
                (
                    "minutes",
                    mochi_i18n::text("ui.workflows.field.interval_minutes"),
                ),
                ("weekdays", mochi_i18n::text("ui.workflows.field.weekdays")),
                (
                    "utc_offset_minutes",
                    mochi_i18n::text("ui.workflows.field.utc_offset_minutes"),
                ),
            ] {
                if let Some(value) = trigger.get(key) {
                    extra.push((
                        format!("/workflow/trigger/{key}"),
                        label.into(),
                        value.clone(),
                    ));
                }
            }
            rows.splice(1..1, extra);
        }
    }
    rows
}
fn value_text(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| serde_json::to_string_pretty(value).unwrap_or_default())
}
fn field_height(path: &str, value: &Value) -> f32 {
    if value_text(value).contains('\n')
        || ["/prompt", "/code", "/system"]
            .iter()
            .any(|key| path.ends_with(key))
        || value.is_object()
        || value.is_array()
    {
        116.
    } else {
        40.
    }
}
fn input_look(p: &Palette) -> FieldLook {
    FieldLook {
        radius: 8.,
        background: Some(p.surface_elevated),
        border: Some(p.border),
        focus_ring: Some(p.focus_ring()),
        ..FieldLook::dialog(p)
    }
}

pub(super) fn action_button(
    list: &mut DrawList,
    s: &mut State,
    r: Rect,
    icon: Icon,
    label: &str,
    hit: Hit,
    p: &Palette,
    primary: bool,
) {
    let hovered = s.hover.as_ref() == Some(&hit);
    if primary {
        list.glass_button(r, 8., p, hovered);
    } else {
        if hovered {
            list.hover_fill(r, 8., p);
        }
        list.rounded_border(r, 8., p.border);
    }
    let color = if primary {
        p.button_foreground()
    } else {
        p.foreground
    };
    let width = text::measure(label, TextStyle::Caption) + 24.;
    let left = r.left + ((r.width() - width) * 0.5).max(8.);
    list.icon_centered(
        Rect::from_size(left, r.top, 16., r.height()),
        icon,
        16.,
        color,
    );
    list.text(
        Rect::new(left + 24., r.top, r.right - 8., r.bottom),
        label,
        TextStyle::Caption,
        color,
    );
    s.tooltips.push((r, label.into()));
    s.hits.push((r, hit));
}
impl State {
    pub fn edit_parameter(&mut self, path: &str) -> Result<(), String> {
        self.apply_node()?;
        if matches!(self.editor, Some(Editor::Rename | Editor::Trigger)) {
            let editor = self.editor.unwrap();
            let raw = serde_json::to_value(
                self.draft
                    .as_ref()
                    .ok_or(mochi_i18n::text("ui.workflows.error.workflow_missing"))?,
            )
            .map_err(|e| e.to_string())?;
            let value = raw
                .pointer(path.strip_prefix("/workflow").unwrap_or(path))
                .ok_or(mochi_i18n::text("ui.workflows.error.parameter_missing"))?;
            self.parameter = path.into();
            self.set_editor(editor, value_text(value));
            self.field.style = TextStyle::Body;
            return Ok(());
        }
        let n = self
            .selected_node
            .and_then(|i| self.draft.as_ref()?.nodes.get(i))
            .ok_or(mochi_i18n::text("ui.workflows.error.select_node_first"))?;
        let mut raw = if path.starts_with("/workflow/") {
            serde_json::to_value(self.draft.as_ref().unwrap())
        } else {
            serde_json::to_value(n)
        }
        .map_err(|e| e.to_string())?;
        if path == "/config/mark_unread"
            && matches!(n.kind.as_str(), "script" | "file_write" | "document_append")
            && raw.pointer(path).is_none()
        {
            raw["config"]["mark_unread"] = Value::Bool(false);
        }
        let pointer = path.strip_prefix("/workflow").unwrap_or(path);
        let value = raw
            .pointer(pointer)
            .ok_or(mochi_i18n::text("ui.workflows.error.parameter_missing"))?;
        let text = value_text(value);
        let rows = form_fields(self, n);
        let visible = self.inspector.height() - 202.;
        self.folded.remove(section(path));
        if visible > 120. {
            let mut top = 8.;
            let mut previous = "";
            for (key, _, value) in rows {
                let group = section(&key);
                if group != previous {
                    top += 40.;
                    previous = group;
                }
                if self.folded.contains(group) {
                    continue;
                }
                let height = field_height(&key, &value);
                if key == path {
                    if top < self.form_scroll {
                        self.form_scroll = top;
                    } else if top + 22. + height > self.form_scroll + visible {
                        self.form_scroll = top + 22. + height - visible;
                    }
                    break;
                }
                top += height + 38.;
            }
        }
        self.parameter = path.into();
        self.set_editor(Editor::Parameter, text);
        if path.ends_with("/code") {
            self.field.style = TextStyle::Mono;
        }
        Ok(())
    }
    pub fn apply_parameter(&mut self) -> Result<(), String> {
        if self.field.text() == self.field_before {
            return Ok(());
        }
        if matches!(
            self.parameter.as_str(),
            "/workflow/name" | "/workflow/description"
        ) {
            if self.parameter == "/workflow/name" && self.field.text().trim().is_empty() {
                return Err(mochi_i18n::text("app.workflows.action.name_required").into());
            }
            self.checkpoint();
            let draft = self
                .draft
                .as_mut()
                .ok_or(mochi_i18n::text("ui.workflows.error.workflow_missing"))?;
            if self.parameter == "/workflow/name" {
                draft.name = self.field.text().into();
            } else {
                draft.description = self.field.text().into();
            }
            self.field_before = self.field.text().into();
            return Ok(());
        }
        if self.parameter.starts_with("/workflow/trigger/") {
            let g = self
                .draft
                .as_ref()
                .ok_or(mochi_i18n::text("ui.workflows.error.workflow_missing"))?;
            let mut raw = serde_json::to_value(&g.trigger).map_err(|e| e.to_string())?;
            let key = self.parameter.trim_start_matches("/workflow/trigger/");
            if key == "type" {
                let offset = raw["utc_offset_minutes"].as_i64().unwrap_or(480);
                raw = match self.field.text() {
                    "manual" => serde_json::json!({"type":"manual"}),
                    "daily" => {
                        serde_json::json!({"type":"daily","time":"09:00","utc_offset_minutes":offset})
                    }
                    "weekly" => {
                        serde_json::json!({"type":"weekly","time":"09:00","weekdays":[1],"utc_offset_minutes":offset})
                    }
                    "interval" => serde_json::json!({"type":"interval","minutes":60}),
                    _ => {
                        return Err(
                            mochi_i18n::text("ui.workflows.error.trigger_unsupported").into()
                        )
                    }
                };
            } else {
                raw[key] = if raw[key].is_string() {
                    Value::String(self.field.text().into())
                } else {
                    serde_json::from_str(self.field.text()).map_err(|e| e.to_string())?
                };
            }
            let trigger = serde_json::from_value(raw).map_err(|e| e.to_string())?;
            let mut probe = Workflow::blank();
            probe.trigger = trigger;
            mochi_core::workflows::validate(&probe)?;
            let reset_scroll = key == "type" && self.editor == Some(Editor::Trigger);
            self.checkpoint();
            self.draft.as_mut().unwrap().trigger = probe.trigger;
            if reset_scroll {
                self.form_scroll = 0.;
            }
            self.field_before = self.field.text().into();
            return Ok(());
        }
        let i = self
            .selected_node
            .ok_or(mochi_i18n::text("ui.workflows.error.select_node_first"))?;
        let n = self
            .draft
            .as_ref()
            .and_then(|g| g.nodes.get(i))
            .ok_or(mochi_i18n::text("ui.workflows.error.node_missing"))?;
        let mut raw = serde_json::to_value(n).map_err(|e| e.to_string())?;
        if self.parameter == "/config/mark_unread"
            && matches!(n.kind.as_str(), "script" | "file_write" | "document_append")
            && raw.pointer(&self.parameter).is_none()
        {
            raw["config"]["mark_unread"] = Value::Bool(false);
        }
        let original = raw
            .pointer_mut(&self.parameter)
            .ok_or(mochi_i18n::text("ui.workflows.error.parameter_missing"))?;
        let reference = |text: &str| {
            ["$input", "$nodes.", "$run.", "$item"]
                .iter()
                .any(|prefix| text.starts_with(prefix))
        };
        let value = if self.parameter.starts_with("/inputs/") && reference(self.field.text()) {
            Value::String(self.field.text().into())
        } else if self.parameter.starts_with("/inputs/") && original.as_str().is_some_and(reference)
        {
            serde_json::from_str(self.field.text())
                .unwrap_or_else(|_| Value::String(self.field.text().into()))
        } else if original.is_string() {
            Value::String(self.field.text().into())
        } else {
            let parsed: Value = serde_json::from_str(self.field.text()).map_err(|_| {
                mochi_i18n::text("ui.workflows.error.invalid_scalar_or_json").to_string()
            })?;
            if (original.is_boolean() && !parsed.is_boolean())
                || (original.is_number() && !parsed.is_number())
                || (original.is_object() && !parsed.is_object())
                || (original.is_array() && !parsed.is_array())
            {
                return Err(mochi_i18n::text("ui.workflows.error.parameter_type_mismatch").into());
            }
            parsed
        };
        *original = value;
        let updated: Node = serde_json::from_value(raw).map_err(|e| e.to_string())?;
        if updated.label.trim().is_empty() {
            return Err(mochi_i18n::text("ui.workflows.error.node_name_required").into());
        }
        self.checkpoint();
        self.draft.as_mut().unwrap().nodes[i] = updated;
        self.field_before = self.field.text().into();
        Ok(())
    }
}
pub fn inspector(list: &mut DrawList, s: &mut State, focused: bool, p: &Palette) {
    let Some(n) = s
        .selected_node
        .and_then(|i| s.graph()?.nodes.get(i))
        .cloned()
    else {
        return;
    };
    let r = s.inspector;
    let (_, color, icon) = super::modern::category(&n.kind);
    let badge = Rect::from_size(r.left + 16., r.top + 16., 32., 32.);
    list.rounded_rect(badge, 9., theme::mix(color, p.surface, 0.12));
    list.icon_centered(badge, icon, 18., color);
    list.text(
        Rect::new(r.left + 60., r.top + 12., r.right - 88., r.top + 37.),
        text::ellipsize(&n.label, TextStyle::Label, r.width() - 148.),
        TextStyle::Label,
        p.foreground,
    );
    super::chrome::icon_button(
        list,
        s,
        Rect::from_size(r.right - 78., r.top + 9., 32., 32.),
        Icon::MORE_HORIZONTAL,
        mochi_i18n::text("ui.workflows.form.node_actions"),
        Hit::NodeActions,
        p,
    );
    super::chrome::icon_button(
        list,
        s,
        Rect::from_size(r.right - 42., r.top + 9., 32., 32.),
        Icon::X,
        mochi_i18n::text("ui.workflows.form.close_node_config"),
        Hit::CloseEditor,
        p,
    );
    list.text(
        Rect::new(r.left + 60., r.top + 35., r.right - 88., r.top + 55.),
        mochi_core::workflows::catalog::label(&n.kind),
        TextStyle::Tiny,
        p.muted,
    );
    for (i, (label, history, icon)) in [
        (
            mochi_i18n::text("ui.workflows.form.configuration"),
            false,
            Icon::SLIDERS_HORIZONTAL,
        ),
        (
            mochi_i18n::text("ui.workflows.form.run_records"),
            true,
            Icon::HISTORY,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let w = (r.width() - 32.) / 2.;
        let tab = Rect::from_size(r.left + 16. + i as f32 * w, r.top + 64., w, 32.);
        let selected = s.node_history == history;
        if selected {
            list.rounded_rect(tab, 7., p.surface_muted);
        } else if s.hover == Some(Hit::ConfigTab(history)) {
            list.hover_fill(tab, 7., p);
        }
        let color = if selected { p.foreground } else { p.muted };
        list.icon_centered(
            Rect::from_size(tab.left + 8., tab.top, 18., tab.height()),
            icon,
            15.,
            color,
        );
        list.text(
            Rect::new(tab.left + 32., tab.top, tab.right - 6., tab.bottom),
            text::ellipsize(label, TextStyle::Caption, tab.width() - 38.),
            TextStyle::Caption,
            color,
        );
        s.hits.push((tab, Hit::ConfigTab(history)));
    }
    list.hline(r.left, r.right, r.top + 98., p.border);
    let body = Rect::new(r.left, r.top + 108., r.right, r.bottom - 94.);
    if s.node_history {
        s.form_height = 24. + s.history.len() as f32 * 58.;
        list.push_clip(body);
        if s.history.is_empty() {
            list.text(
                Rect::new(
                    body.left + 20.,
                    body.top + 50.,
                    body.right - 20.,
                    body.top + 90.,
                ),
                mochi_i18n::text("ui.workflows.form.no_run_records"),
                TextStyle::Label,
                p.muted,
            );
        }
        for (i, run) in s.history.clone().iter().enumerate() {
            let row = Rect::from_size(
                body.left + 16.,
                body.top + 12. + i as f32 * 58. - s.form_scroll,
                body.width() - 32.,
                48.,
            );
            if row.top >= body.top && row.bottom <= body.bottom {
                button(
                    list,
                    s,
                    row,
                    &format!(
                        "{} · {}",
                        chrono::DateTime::from_timestamp_millis(run.started_at)
                            .map(|d| d
                                .with_timezone(&chrono::Local)
                                .format("%m-%d %H:%M")
                                .to_string())
                            .unwrap_or_default(),
                        super::painting::status(&run.status)
                    ),
                    Hit::RunHistory(i),
                    p,
                    false,
                );
            }
        }
        list.pop_clip();
        return;
    }
    list.push_clip(body);
    let mut y = body.top + 8. - s.form_scroll;
    let mut previous = "";
    for (path, label, value) in form_fields(s, &n) {
        let group = section(&path);
        if group != previous {
            let header = Rect::from_size(r.left + 16., y, r.width() - 32., 30.);
            if header.top >= body.top && header.bottom <= body.bottom {
                if s.hover == Some(Hit::Section(group.into())) {
                    list.hover_fill(header, 6., p);
                }
                list.text(
                    Rect::new(
                        header.left + 2.,
                        header.top,
                        header.right - 24.,
                        header.bottom,
                    ),
                    group,
                    TextStyle::Label,
                    p.foreground,
                );
                list.icon_centered(
                    Rect::from_size(header.right - 22., header.top, 20., header.height()),
                    if s.folded.contains(group) {
                        Icon::CHEVRON_RIGHT
                    } else {
                        Icon::CHEVRON_DOWN
                    },
                    15.,
                    p.muted,
                );
                s.hits.push((header, Hit::Section(group.into())));
            }
            y += 40.;
            previous = group;
        }
        if s.folded.contains(group) {
            continue;
        }
        let label = label.split(" · ").last().unwrap_or(&label).to_owned();
        let mut content = if s.editor == Some(Editor::Parameter) && s.parameter == path {
            s.field.text().to_owned()
        } else {
            value_text(&value)
        };
        if path == "/config/provider_id"
            && !(s.editor == Some(Editor::Parameter) && s.parameter == path)
        {
            content = if content.is_empty() {
                mochi_i18n::text("ui.workflows.form.default_provider").into()
            } else {
                s.provider_labels
                    .iter()
                    .find(|(id, _)| id == &content)
                    .map(|(_, label)| label.clone())
                    .unwrap_or(content)
            };
        }
        let height = field_height(&path, &value);
        let multiline = height > 40.;
        let variable = path.starts_with("/inputs/");
        let provider = path == "/config/provider_id";
        let editing = s.editor == Some(Editor::Parameter) && s.parameter == path && focused;
        let field = Rect::from_size(r.left + 16., y + 22., r.width() - 32., height);
        let reference_label = s.reference_label(&content);
        if field.bottom >= body.top && y < body.bottom {
            list.text(
                Rect::new(field.left, y, field.right, y + 22.),
                text::ellipsize(&label, TextStyle::Caption, field.width()),
                TextStyle::Caption,
                p.foreground,
            );
            let choices = parameter_choices(&path);
            if variable && !editing {
                list.rounded_rect(field, 8., p.surface_elevated);
                list.rounded_border(field, 8., p.border);
                let display = if content.is_empty() {
                    mochi_i18n::text("ui.workflows.form.choose_or_enter_variable")
                } else {
                    &reference_label
                };
                list.text(
                    Rect::new(
                        field.left + 12.,
                        field.top + 8.,
                        field.right - 30.,
                        field.bottom - 6.,
                    ),
                    text::ellipsize(
                        &display.replace('\n', " "),
                        TextStyle::Caption,
                        field.width() - 44.,
                    ),
                    TextStyle::Caption,
                    p.foreground,
                );
                list.icon_centered(
                    Rect::from_size(field.right - 28., field.top, 20., 40.),
                    Icon::CHEVRON_DOWN,
                    15.,
                    p.muted,
                );
                s.hits
                    .push((field.intersect(&body), Hit::VariablePicker(path.clone())));
            } else if value.is_boolean() && !variable {
                let on = content == "true";
                let track = Rect::from_size(field.right - 42., field.top + 8., 36., 20.);
                list.toggle_switch(track, on, p);
                list.text(
                    Rect::new(field.left, field.top, track.left - 8., field.bottom),
                    if on {
                        mochi_i18n::text("ui.workflows.state.enabled")
                    } else {
                        mochi_i18n::text("ui.workflows.state.disabled")
                    },
                    TextStyle::Caption,
                    p.muted,
                );
                s.hits
                    .push((field.intersect(&body), Hit::Parameter(path.clone())));
            } else if !choices.is_empty() {
                let label = choices
                    .iter()
                    .find(|(key, _)| *key == content)
                    .map(|(_, label)| *label)
                    .unwrap_or(&content);
                list.rounded_rect(field, 8., p.surface_elevated);
                list.rounded_border(field, 8., p.border);
                list.text(
                    Rect::new(field.left + 10., field.top, field.right - 30., field.bottom),
                    label,
                    TextStyle::Label,
                    p.foreground,
                );
                list.icon_centered(
                    Rect::from_size(field.right - 24., field.top, 20., field.height()),
                    Icon::CHEVRON_DOWN,
                    15.,
                    p.muted,
                );
                s.hits
                    .push((field.intersect(&body), Hit::Parameter(path.clone())));
            } else if s.editor == Some(Editor::Parameter)
                && s.parameter == path
                && field.top >= body.top
                && field.bottom <= body.bottom
            {
                let edit = if variable {
                    Rect::new(field.left, field.top, field.right - 34., field.bottom)
                } else {
                    field
                };
                s.field_rect = edit;
                s.field
                    .paint_multiline_with_look(list, edit, focused, p, input_look(p));
                if variable {
                    super::chrome::icon_button(
                        list,
                        s,
                        Rect::from_size(field.right - 32., field.top, 32., 40.),
                        Icon::CHEVRON_DOWN,
                        mochi_i18n::text("ui.workflows.form.insert_variable"),
                        Hit::VariablePicker(path.clone()),
                        p,
                    );
                }
            } else {
                list.rounded_rect(field, 8., p.surface_elevated);
                let hovered = s.hover == Some(Hit::Parameter(path.clone()));
                list.rounded_border(
                    field,
                    8.,
                    if hovered { p.border_strong() } else { p.border },
                );
                let value = if content.is_empty() {
                    mochi_i18n::text("ui.workflows.form.click_to_fill")
                } else {
                    &content
                };
                if multiline {
                    let mut preview = TextField::localized("ui.workflows.form.click_to_fill");
                    if path.ends_with("/code") {
                        preview.style = TextStyle::Mono;
                    }
                    preview.set_text(mochi_core::text_util::truncate_chars(value, 2000));
                    preview.paint_multiline_with_look(list, field, false, p, input_look(p));
                } else {
                    list.text(
                        Rect::new(
                            field.left + 10.,
                            field.top + 8.,
                            field.right - if provider { 30. } else { 10. },
                            field.bottom - 6.,
                        ),
                        text::ellipsize(
                            &value.replace('\n', " "),
                            TextStyle::Label,
                            field.width() - if provider { 40. } else { 20. },
                        ),
                        TextStyle::Label,
                        p.foreground,
                    );
                    if provider {
                        list.icon_centered(
                            Rect::from_size(field.right - 28., field.top, 20., field.height()),
                            Icon::CHEVRON_DOWN,
                            15.,
                            p.muted,
                        );
                    }
                }
                let hit = field.intersect(&body);
                if !hit.is_empty() {
                    s.hits.push((hit, Hit::Parameter(path.clone())));
                }
            }
        }
        y += height + 38.;
    }
    s.form_height = (y + s.form_scroll - body.top).max(0.);
    list.pop_clip();
    if s.form_height > body.height() && body.height() > 0. {
        let height = (body.height() * body.height() / s.form_height).max(24.);
        let top =
            body.top + (body.height() - height) * s.form_scroll / (s.form_height - body.height());
        list.rounded_rect(
            Rect::from_size(r.right - 6., top, 3., height),
            1.5,
            p.border,
        );
    }
    list.hline(r.left, r.right, r.bottom - 86., p.border);
    let note = Rect::new(r.left + 16., r.bottom - 79., r.right - 16., r.bottom - 57.);
    let message = if s.error.is_empty() {
        mochi_i18n::text("ui.workflows.form.apply_hint")
    } else {
        &s.error
    };
    list.text(
        note,
        text::ellipsize(message, TextStyle::Tiny, note.width()),
        TextStyle::Tiny,
        if s.error.is_empty() {
            p.muted
        } else {
            p.danger
        },
    );
    if !s.error.is_empty() {
        s.tooltips.push((note, s.error.clone()));
    }
    let primary_width = (r.width() * 0.32).clamp(80., 116.);
    action_button(
        list,
        s,
        Rect::new(
            r.right - 16. - primary_width,
            r.bottom - 50.,
            r.right - 16.,
            r.bottom - 14.,
        ),
        Icon::CHECK,
        mochi_i18n::text("ui.workflows.common.apply"),
        Hit::Apply,
        p,
        true,
    );
    action_button(
        list,
        s,
        Rect::new(
            r.left + 16.,
            r.bottom - 50.,
            r.right - 24. - primary_width,
            r.bottom - 14.,
        ),
        Icon::CODE2,
        if r.width() < 300. {
            "JSON"
        } else {
            mochi_i18n::text("ui.workflows.form.advanced_json")
        },
        Hit::Advanced,
        p,
        false,
    );
}

pub fn palette(list: &mut DrawList, s: &mut State, p: &Palette) {
    let r = if !s.palette_rect.is_empty() && s.palette_rect.left < s.canvas.left {
        s.palette_rect
    } else {
        Rect::from_size(
            s.canvas.left + 12.,
            s.canvas.top + 10.,
            (s.canvas.width() - 24.).clamp(100., 280.),
            (s.canvas.height() - 20.).max(60.),
        )
    };
    s.palette_rect = r;
    list.rounded_rect(r, 10., p.surface_elevated);
    list.rounded_border(r, 10., p.border);
    s.hits.push((r, Hit::Parameters));
    list.text(
        Rect::new(r.left + 16., r.top + 12., r.right - 16., r.top + 36.),
        mochi_i18n::text("ui.workflows.form.node_library"),
        TextStyle::Label,
        p.foreground,
    );
    super::chrome::icon_button(
        list,
        s,
        Rect::from_size(r.right - 44., r.top + 8., 32., 30.),
        crate::ui::icons::Icon::PANEL_LEFT_CLOSE,
        mochi_i18n::text("ui.workflows.form.collapse_node_library"),
        Hit::Add,
        p,
    );
    s.search_rect = Rect::new(r.left + 10., r.top + 44., r.right - 10., r.top + 80.);
    s.search.paint(
        list,
        s.search_rect,
        s.searching,
        p,
        crate::ui::widgets::FieldLook::dialog(p),
    );
    s.hits.push((s.search_rect, Hit::PaletteSearch));
    let body = Rect::new(r.left + 8., r.top + 92., r.right - 8., r.bottom - 42.);
    list.text(
        Rect::new(r.left + 14., r.bottom - 36., r.right - 14., r.bottom - 8.),
        mochi_i18n::text("ui.workflows.form.add_or_drag_nodes"),
        TextStyle::Tiny,
        p.muted,
    );
    list.push_clip(body);
    let query = s.search.text().to_lowercase();
    let mut y = body.top - s.scroll;
    for category in [
        mochi_i18n::text("ui.workflows.category.trigger"),
        "AI",
        mochi_i18n::text("ui.workflows.category.logic"),
        mochi_i18n::text("ui.workflows.category.scripts"),
        mochi_i18n::text("ui.workflows.category.data"),
        mochi_i18n::text("ui.workflows.category.output"),
    ] {
        let items: Vec<_> = mochi_core::workflows::catalog::KINDS
            .iter()
            .enumerate()
            .filter(|(_, kind)| {
                super::modern::category(kind).0 == category
                    && (mochi_core::workflows::catalog::label(kind)
                        .to_lowercase()
                        .contains(&query)
                        || kind.contains(&query)
                        || category.to_lowercase().contains(&query))
            })
            .collect();
        if items.is_empty() {
            continue;
        }
        list.text(
            Rect::from_size(body.left + 8., y, body.width() - 16., 26.),
            category,
            TextStyle::Tiny,
            p.muted,
        );
        y += 28.;
        for (i, kind) in items {
            let row = Rect::from_size(body.left, y, body.width(), 54.);
            if row.top >= body.top && row.bottom <= body.bottom {
                if s.hover == Some(Hit::Kind(i)) {
                    list.hover_fill(row, 7., p);
                }
                list.text(
                    Rect::new(row.left + 38., row.top + 4., row.right - 4., row.top + 26.),
                    mochi_core::workflows::catalog::label(kind),
                    TextStyle::Caption,
                    p.foreground,
                );
                let n = Node::new("preview", kind, 0., 0.);
                let description = super::modern::preview(&n).0;
                list.text(
                    Rect::new(
                        row.left + 38.,
                        row.top + 27.,
                        row.right - 4.,
                        row.bottom - 4.,
                    ),
                    text::ellipsize(&description, TextStyle::Tiny, row.width() - 42.),
                    TextStyle::Tiny,
                    p.muted,
                );
                s.hits.push((row, Hit::Kind(i)));
                let (_, color, icon) = super::modern::category(kind);
                list.icon_centered(
                    Rect::from_size(row.left + 6., row.top + 10., 20., 20.),
                    icon,
                    16.,
                    color,
                );
            }
            y += 58.;
        }
    }
    list.pop_clip();
}
