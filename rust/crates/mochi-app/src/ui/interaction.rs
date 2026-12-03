//! Shared queries over painted hit regions and one-dimensional scroll bounds.

use super::layout::Rect;

/// Query custom hit records or transformed rectangles without copying their storage.
pub fn hit_region<T>(
    entries: impl IntoIterator<Item = T>,
    x: f32,
    y: f32,
    mut rect_of: impl FnMut(&T) -> Rect,
) -> Option<T> {
    entries
        .into_iter()
        .find(|entry| rect_of(entry).contains(x, y))
}

/// A borrowed view keeps layout storage unchanged while making hit priority explicit.
pub struct HitList<'a, T> {
    entries: &'a [(Rect, T)],
}

impl<'a, T> HitList<'a, T> {
    pub fn new(entries: &'a [(Rect, T)]) -> Self {
        Self { entries }
    }

    /// Earlier entries win, using the same half-open boundaries as `Rect::contains`.
    pub fn first_at(&self, x: f32, y: f32) -> Option<&'a (Rect, T)> {
        hit_region(self.entries, x, y, |(rect, _)| *rect)
    }

    /// Later painted entries win.
    pub fn last_at(&self, x: f32, y: f32) -> Option<&'a (Rect, T)> {
        hit_region(self.entries.iter().rev(), x, y, |(rect, _)| *rect)
    }

    pub fn first_at_where(
        &self,
        x: f32,
        y: f32,
        mut eligible: impl FnMut(&T) -> bool,
    ) -> Option<&'a (Rect, T)> {
        self.entries
            .iter()
            .find(|(rect, hit)| rect.contains(x, y) && eligible(hit))
    }

    pub fn last_at_where(
        &self,
        x: f32,
        y: f32,
        mut eligible: impl FnMut(&T) -> bool,
    ) -> Option<&'a (Rect, T)> {
        self.entries
            .iter()
            .rev()
            .find(|(rect, hit)| rect.contains(x, y) && eligible(hit))
    }

    pub fn first_rect(&self, target: &T) -> Option<Rect>
    where
        T: PartialEq,
    {
        self.entries
            .iter()
            .find(|(_, hit)| hit == target)
            .map(|(rect, _)| *rect)
    }

    pub fn last_rect(&self, target: &T) -> Option<Rect>
    where
        T: PartialEq,
    {
        self.entries
            .iter()
            .rev()
            .find(|(_, hit)| hit == target)
            .map(|(rect, _)| *rect)
    }
}

/// One axis, in the caller's units. Wheel conversion and viewport policy stay local.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ScrollState {
    offset: f32,
    max_offset: f32,
}

impl ScrollState {
    pub fn new(content_extent: f32, viewport_extent: f32) -> Self {
        Self::from_overflow(content_extent - viewport_extent)
    }

    pub fn from_overflow(overflow: f32) -> Self {
        Self::from_max(overflow.max(0.0))
    }

    /// `max_offset` must be nonnegative, as required by `f32::clamp`.
    pub fn from_max(max_offset: f32) -> Self {
        Self {
            offset: 0.0,
            max_offset,
        }
    }

    pub fn max_offset(self) -> f32 {
        self.max_offset
    }

    pub fn clamp(self, offset: f32) -> f32 {
        offset.clamp(0.0, self.max_offset)
    }

    pub fn with_offset(mut self, offset: f32) -> Self {
        self.offset = self.clamp(offset);
        self
    }

    pub fn offset(self) -> f32 {
        self.offset
    }

    pub fn scroll_by(&mut self, delta: f32) {
        self.offset = self.clamp(self.offset + delta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_clipping_and_duplicate_lookup_are_independent() {
        let first = Rect::from_size(0.0, 0.0, 20.0, 20.0);
        let last = Rect::from_size(10.0, 0.0, 20.0, 20.0);
        let entries = [(first, "body"), (last, "control"), (last, "body")];
        let hits = HitList::new(&entries);
        assert_eq!(hits.first_at(15.0, 5.0), Some(&entries[0]));
        assert_eq!(hits.last_at(15.0, 5.0), Some(&entries[2]));
        assert_eq!(
            hits.last_at_where(15.0, 5.0, |hit| *hit != "body"),
            Some(&entries[1])
        );
        assert_eq!(hits.first_rect(&"body"), Some(first));
        assert_eq!(hits.last_rect(&"body"), Some(last));
        assert_eq!(hits.first_rect(&"missing"), None);
    }

    #[test]
    fn half_open_empty_and_nonfinite_hits_follow_rect_contains() {
        let entries = [
            (Rect::ZERO, 0),
            (Rect::from_size(0.0, 0.0, 10.0, 10.0), 1),
            (Rect::from_size(10.0, 0.0, 10.0, 10.0), 2),
        ];
        let hits = HitList::new(&entries);
        assert_eq!(hits.first_at(0.0, 0.0), Some(&entries[1]));
        assert_eq!(hits.first_at(10.0, 0.0), Some(&entries[2]));
        for (x, y) in [
            (20.0, 5.0),
            (5.0, 10.0),
            (f32::NAN, 5.0),
            (f32::INFINITY, 5.0),
        ] {
            assert!(hits.last_at(x, y).is_none());
        }
        let empty: [(Rect, String); 0] = [];
        assert!(HitList::new(&empty).first_at(0.0, 0.0).is_none());
    }

    #[test]
    fn custom_records_can_be_borrowed_or_moved_without_clone() {
        struct Region {
            rect: Rect,
            action: String,
        }
        let regions = [Region {
            rect: Rect::from_size(10.0, 10.0, 20.0, 20.0),
            action: "select".into(),
        }];
        let borrowed = hit_region(&regions, 15.0, 15.0, |region| region.rect).unwrap();
        assert!(std::ptr::eq(borrowed, &regions[0]));
        let owned = hit_region(regions, 15.0, 15.0, |region| region.rect).unwrap();
        assert_eq!(owned.action, "select");
    }

    #[test]
    fn eligibility_is_checked_only_inside_the_region() {
        let entries = [
            (Rect::ZERO, "outside"),
            (Rect::from_size(0.0, 0.0, 10.0, 10.0), "body"),
            (Rect::from_size(0.0, 0.0, 10.0, 10.0), "control"),
        ];
        let mut visited = Vec::new();
        let result = HitList::new(&entries).first_at_where(5.0, 5.0, |hit| {
            visited.push(*hit);
            *hit == "control"
        });
        assert_eq!(result, Some(&entries[2]));
        assert_eq!(visited, ["body", "control"]);
    }

    #[test]
    fn scroll_bounds_preserve_fractional_offsets_and_caller_units() {
        let mut pixels = ScrollState::new(240.5, 100.0).with_offset(20.25);
        assert_eq!(pixels.max_offset(), 140.5);
        pixels.scroll_by(-5.5);
        assert_eq!(pixels.offset(), 14.75);
        pixels.scroll_by(1000.0);
        assert_eq!(pixels.offset(), 140.5);
        pixels.scroll_by(-1000.0);
        assert_eq!(pixels.offset(), 0.0);
        let pages = ScrollState::new(8.0, 1.0).with_offset(4.0);
        assert_eq!(pages.offset(), 4.0);
        assert_eq!(pages.max_offset(), 7.0);
        assert_eq!(ScrollState::new(20.0, 100.0).clamp(5.0), 0.0);
    }

    #[test]
    fn scroll_float_behavior_matches_existing_max_and_clamp() {
        assert_eq!(ScrollState::new(f32::NAN, 100.0).max_offset(), 0.0);
        let bounds = ScrollState::from_max(12.5);
        assert!(bounds.clamp(f32::NAN).is_nan());
        assert_eq!(bounds.clamp(f32::INFINITY), 12.5);
        assert_eq!(bounds.clamp(f32::NEG_INFINITY), 0.0);
    }
}
