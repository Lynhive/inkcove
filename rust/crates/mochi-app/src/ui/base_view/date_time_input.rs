//! 多维表格日期时间选择器的键盘导航与草稿编辑逻辑。
use super::models::DateTimeSnapshot;
use super::*;

impl DateTimePicker {
    fn max_digits(part: DateTimePart) -> u8 {
        if part == DateTimePart::Year {
            4
        } else {
            2
        }
    }

    fn value(self, part: DateTimePart) -> u32 {
        match part {
            DateTimePart::Year => self.year as u32,
            DateTimePart::Month => self.month,
            DateTimePart::Day => self.day,
            DateTimePart::Hour => self.hour,
            DateTimePart::Minute => self.minute,
        }
    }

    fn snapshot(self) -> DateTimeSnapshot {
        DateTimeSnapshot {
            year: self.year,
            month: self.month,
            day: self.day,
            hour: self.hour,
            minute: self.minute,
        }
    }

    fn restore(&mut self, snapshot: DateTimeSnapshot) {
        self.year = snapshot.year;
        self.month = snapshot.month;
        self.day = snapshot.day;
        self.hour = snapshot.hour;
        self.minute = snapshot.minute;
    }

    pub(super) fn part_value(self, part: DateTimePart) -> String {
        if self.focus == part && self.input_digits > 0 {
            return self.input_buffer.to_string();
        }
        match part {
            DateTimePart::Year => format!("{:04}", self.year),
            _ => format!("{:02}", self.value(part)),
        }
    }

    pub(super) fn reset_input(&mut self) {
        self.input_digits = 0;
        self.input_buffer = 0;
        self.input_original = self.snapshot();
    }

    pub(super) fn set_focus(&mut self, part: DateTimePart) {
        self.commit_input();
        self.focus = part;
        self.reset_input();
    }

    fn apply_input_value(&mut self, value: u32) {
        match self.focus {
            DateTimePart::Year => self.year = (value as i32).clamp(1, 9999),
            DateTimePart::Month => self.month = value.clamp(1, 12),
            DateTimePart::Day => {
                self.day = value.clamp(1, Self::days_in_month(self.year, self.month));
            }
            DateTimePart::Hour => self.hour = value.min(23),
            DateTimePart::Minute => self.minute = value.min(59),
        }
        self.normalize_day();
    }

    pub(super) fn commit_input(&mut self) {
        if self.input_digits > 0 {
            self.apply_input_value(self.input_buffer);
        }
        self.reset_input();
    }

    fn type_digit(&mut self, digit: u32) {
        let max_digits = Self::max_digits(self.focus);
        if self.input_digits >= max_digits {
            self.reset_input();
        }
        if self.input_digits == 0 {
            self.input_original = self.snapshot();
            self.input_buffer = 0;
        }
        self.input_buffer = self.input_buffer * 10 + digit;
        self.input_digits += 1;

        // Wait for a full segment before changing the calendar date. This keeps
        // partial year entry from temporarily making the selected date invalid.
        if self.input_digits == max_digits {
            self.apply_input_value(self.input_buffer);
        }
    }

    fn backspace(&mut self) {
        if self.input_digits == 0 {
            return;
        }
        self.input_buffer /= 10;
        self.input_digits -= 1;
        // A partially edited segment is still only a buffer. Restore the valid
        // draft value until the segment is complete or the user leaves it.
        self.restore(self.input_original);
    }

    pub(super) fn shift_month(&mut self, delta: i32) {
        let current = (i64::from(self.year) - 1) * 12 + i64::from(self.month - 1);
        let last = 9999_i64 * 12 - 1;
        let shifted = (current + i64::from(delta)).clamp(0, last);
        self.year = (shifted / 12 + 1) as i32;
        self.month = (shifted % 12 + 1) as u32;
        self.normalize_day();
    }

    fn shift_day(&mut self, delta: i64) {
        let Some(date) = NaiveDate::from_ymd_opt(self.year, self.month, self.day) else {
            return;
        };
        let Some(mut date) = date.checked_add_signed(chrono::Duration::days(delta)) else {
            return;
        };
        if date.year() < 1 {
            date = NaiveDate::from_ymd_opt(1, 1, 1).unwrap();
        } else if date.year() > 9999 {
            date = NaiveDate::from_ymd_opt(9999, 12, 31).unwrap();
        }
        self.year = date.year();
        self.month = date.month();
        self.day = date.day();
    }

    pub(super) fn select_day(&mut self, day: u32) {
        self.day = day.clamp(1, Self::days_in_month(self.year, self.month));
        self.set_focus(DateTimePart::Day);
    }

    fn tab_focus(&mut self, reverse: bool) {
        const PARTS: [DateTimePart; 5] = [
            DateTimePart::Year,
            DateTimePart::Month,
            DateTimePart::Day,
            DateTimePart::Hour,
            DateTimePart::Minute,
        ];
        let index = PARTS
            .iter()
            .position(|part| *part == self.focus)
            .unwrap_or(0);
        let next = if reverse {
            (index + PARTS.len() - 1) % PARTS.len()
        } else {
            (index + 1) % PARTS.len()
        };
        self.set_focus(PARTS[next]);
    }
}

impl State {
    /// True while the date-time popup owns keyboard and character input.
    pub fn date_time_input_active(&self) -> bool {
        matches!(self.popup, Some(Popup::DateTime(..))) && self.date_time_picker.is_some()
    }

    /// Process picker keydown. Returning false leaves modal scope routing to
    /// consume unsupported keys without sending them to the document editor.
    pub fn date_time_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        if !self.date_time_input_active() {
            return false;
        }
        if ctrl {
            return false;
        }
        match key {
            0x1b => {
                self.activate(Hit::DateTimeDismiss);
                true
            }
            0x0d => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.commit_input();
                }
                self.activate(Hit::DateTimeConfirm);
                true
            }
            0x09 => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.tab_focus(shift);
                }
                true
            }
            0x08 => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.backspace();
                }
                true
            }
            0x25..=0x28 => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.commit_input();
                    match (picker.focus, key) {
                        (DateTimePart::Day, 0x25) => picker.shift_day(-1),
                        (DateTimePart::Day, 0x27) => picker.shift_day(1),
                        (DateTimePart::Day, 0x26) => picker.shift_day(-7),
                        (DateTimePart::Day, 0x28) => picker.shift_day(7),
                        (_, 0x25) => {
                            let focus = picker.focus;
                            picker.adjust(focus, -1);
                        }
                        (_, 0x26 | 0x27) => {
                            let focus = picker.focus;
                            picker.adjust(focus, 1);
                        }
                        (_, 0x28) => {
                            let focus = picker.focus;
                            picker.adjust(focus, -1);
                        }
                        _ => unreachable!(),
                    }
                }
                true
            }
            0x21 | 0x22 => {
                if let Some(picker) = self.date_time_picker.as_mut() {
                    picker.commit_input();
                    picker.shift_month(if key == 0x21 { -1 } else { 1 });
                }
                true
            }
            _ => false,
        }
    }

    /// Consume picker characters, accepting only ASCII digits into the focused
    /// date/time segment. Controls and other text never fall through to a file.
    pub fn date_time_char(&mut self, ch: char) -> bool {
        if !self.date_time_input_active() {
            return false;
        }
        let Some(picker) = self.date_time_picker.as_mut() else {
            return false;
        };
        if ch.is_ascii_digit() {
            picker.type_digit(ch as u32 - '0' as u32);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker_state() -> State {
        let mut document = create_base_document();
        document.tables[0].fields[0].field_type = FieldType::DateTime;
        document.tables[0].records.push(BaseRecord {
            id: "record-1".into(),
            ..Default::default()
        });
        let raw = serialize_base_document(&document).unwrap();
        let mut state = State::parse(raw).unwrap();
        state.editing = true;
        state.activate(Hit::Cell(0, 0));
        let picker = state.date_time_picker.as_mut().unwrap();
        picker.year = 2024;
        picker.month = 3;
        picker.day = 31;
        picker.hour = 9;
        picker.minute = 15;
        picker.focus = DateTimePart::Day;
        picker.reset_input();
        state
    }

    fn selected(state: &State) -> DateTimePicker {
        state.date_time_picker.unwrap()
    }

    #[test]
    fn date_time_input_requires_the_matching_popup() {
        let mut state = picker_state();
        assert!(state.date_time_input_active());
        state.popup = None;
        assert!(!state.date_time_input_active());
        assert!(!state.date_time_key(0x0d, false, false));
        assert!(!state.date_time_char('2'));
    }

    #[test]
    fn date_segments_accept_digits_and_backspace_without_committing() {
        let mut state = picker_state();
        let original = state.document.clone();
        state.activate(Hit::DateTimeFocus(DateTimePart::Year));
        for ch in ['2', '0', '3', '0'] {
            assert!(state.date_time_char(ch));
        }
        assert_eq!(selected(&state).year, 2030);
        state.activate(Hit::DateTimeFocus(DateTimePart::Month));
        assert!(state.date_time_char('0'));
        assert!(state.date_time_char('2'));
        assert_eq!(selected(&state).month, 2);
        assert_eq!(selected(&state).day, 28);
        assert!(state.date_time_key(0x08, false, false));
        assert_eq!(selected(&state).month, 3, "partial digits stay buffered");
        assert_eq!(selected(&state).part_value(DateTimePart::Month), "0");
        assert_eq!(state.document, original, "typing only edits the draft");
    }

    #[test]
    fn tab_cycles_segments_and_day_arrows_cross_months_safely() {
        let mut state = picker_state();
        assert!(state.date_time_key(0x09, false, false));
        assert_eq!(selected(&state).focus, DateTimePart::Hour);
        assert!(state.date_time_key(0x09, true, false));
        assert_eq!(selected(&state).focus, DateTimePart::Day);

        state.date_time_picker.as_mut().unwrap().day = 1;
        assert!(state.date_time_key(0x25, false, false));
        assert_eq!(
            (
                selected(&state).year,
                selected(&state).month,
                selected(&state).day
            ),
            (2024, 2, 29)
        );
        assert!(state.date_time_key(0x21, false, false));
        assert_eq!(
            (
                selected(&state).year,
                selected(&state).month,
                selected(&state).day
            ),
            (2024, 1, 29)
        );

        let picker = state.date_time_picker.as_mut().unwrap();
        picker.year = 9999;
        picker.month = 12;
        picker.day = 31;
        picker.reset_input();
        assert!(state.date_time_key(0x27, false, false));
        assert_eq!(
            (
                selected(&state).year,
                selected(&state).month,
                selected(&state).day
            ),
            (9999, 12, 31)
        );
    }

    #[test]
    fn day_arrows_clamp_at_supported_year_boundaries() {
        let mut state = picker_state();
        {
            let picker = state.date_time_picker.as_mut().unwrap();
            picker.year = 1;
            picker.month = 1;
            picker.day = 1;
            picker.reset_input();
        }
        assert!(state.date_time_key(0x25, false, false));
        assert_eq!(
            (
                selected(&state).year,
                selected(&state).month,
                selected(&state).day
            ),
            (1, 1, 1)
        );

        {
            let picker = state.date_time_picker.as_mut().unwrap();
            picker.year = 9999;
            picker.month = 12;
            picker.day = 31;
            picker.reset_input();
        }
        assert!(state.date_time_key(0x27, false, false));
        assert_eq!(
            (
                selected(&state).year,
                selected(&state).month,
                selected(&state).day
            ),
            (9999, 12, 31)
        );
    }

    #[test]
    fn vertical_arrows_increment_non_day_segments_and_move_days_by_a_week() {
        let mut state = picker_state();
        for part in [
            DateTimePart::Year,
            DateTimePart::Month,
            DateTimePart::Hour,
            DateTimePart::Minute,
        ] {
            {
                let picker = state.date_time_picker.as_mut().unwrap();
                picker.set_focus(part);
            }
            let before = selected(&state).value(part);
            assert!(state.date_time_key(0x26, false, false));
            assert_eq!(
                selected(&state).value(part),
                before + 1,
                "Up increments {part:?}"
            );
            assert!(state.date_time_key(0x28, false, false));
            assert_eq!(
                selected(&state).value(part),
                before,
                "Down decrements {part:?}"
            );
            assert!(state.date_time_key(0x25, false, false));
            assert_eq!(
                selected(&state).value(part),
                before - 1,
                "Left decrements {part:?}"
            );
            assert!(state.date_time_key(0x27, false, false));
            assert_eq!(
                selected(&state).value(part),
                before,
                "Right increments {part:?}"
            );
        }

        state
            .date_time_picker
            .as_mut()
            .unwrap()
            .set_focus(DateTimePart::Day);
        let before = selected(&state).day;
        assert!(state.date_time_key(0x26, false, false));
        assert_eq!(selected(&state).day, before - 7);
        assert!(state.date_time_key(0x28, false, false));
        assert_eq!(selected(&state).day, before);
    }

    #[test]
    fn selecting_a_day_updates_only_the_draft_until_enter_confirms() {
        let mut state = picker_state();
        state.activate(Hit::DateTimeSelectDay(12));
        assert_eq!(selected(&state).day, 12);
        assert!(state.table().records[0].values.is_empty());
        assert!(state.date_time_key(0x0d, false, false));
        assert_eq!(
            state.table().records[0].values[&state.table().fields[0].id],
            json!("2024-03-12T09:15")
        );
        assert!(!state.date_time_input_active());
    }

    #[test]
    fn escape_dismisses_without_saving_and_day_selection_clamps_in_month() {
        let mut state = picker_state();
        state.activate(Hit::DateTimeSelectDay(31));
        state.activate(Hit::DateTimeFocus(DateTimePart::Month));
        state.date_time_char('0');
        state.date_time_char('2');
        state.activate(Hit::DateTimeSelectDay(31));
        assert_eq!((selected(&state).month, selected(&state).day), (2, 29));
        assert!(state.date_time_key(0x1b, false, false));
        assert!(!state.date_time_input_active());
        assert!(state.table().records[0].values.is_empty());
    }
}
