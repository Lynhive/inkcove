//! One run owns one latch. A scheduled UI frame keeps it closed to text deltas.
use std::sync::atomic::{AtomicU8, Ordering};

const PENDING: u8 = 1;
const URGENT: u8 = 2;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Control,
    ModelStart,
    Reasoning,
    Content,
}

impl Kind {
    pub(super) fn of(event: &super::RunEvent) -> Self {
        match event {
            super::RunEvent::ModelStart => Self::ModelStart,
            super::RunEvent::Reasoning(_) => Self::Reasoning,
            super::RunEvent::Content(_) => Self::Content,
            _ => Self::Control,
        }
    }
}

#[derive(Default)]
pub struct RunWake {
    flags: AtomicU8,
    seen_deltas: AtomicU8,
}

impl RunWake {
    /// Call only after successfully enqueuing the event. Urgency can promote an
    /// already scheduled text frame without posting for every following delta.
    pub(super) fn publish(&self, kind: Kind) -> bool {
        let urgent = match kind {
            Kind::ModelStart => {
                self.seen_deltas.store(0, Ordering::Relaxed);
                true
            }
            Kind::Reasoning | Kind::Content => {
                let bit = if matches!(kind, Kind::Reasoning) {
                    1
                } else {
                    2
                };
                self.seen_deltas.fetch_or(bit, Ordering::Relaxed) & bit == 0
            }
            Kind::Control => true,
        };
        let flags = PENDING | if urgent { URGENT } else { 0 };
        let previous = self.flags.fetch_or(flags, Ordering::AcqRel);
        previous & PENDING == 0 || (urgent && previous & URGENT == 0)
    }

    pub fn pending(&self) -> bool {
        self.flags.load(Ordering::Acquire) & PENDING != 0
    }

    pub fn urgent(&self) -> bool {
        self.flags.load(Ordering::Acquire) & URGENT != 0
    }

    /// Clear BEFORE draining the channel. A producer racing with the drain then
    /// either joins that drain or posts a fresh wake; never clear at its end.
    pub fn begin_drain(&self) {
        self.flags.fetch_and(!(PENDING | URGENT), Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_deltas_are_immediate_and_bursts_share_one_pending_wake() {
        let wake = RunWake::default();
        assert!(wake.publish(Kind::ModelStart));
        wake.begin_drain();
        assert!(wake.publish(Kind::Reasoning));
        assert!(wake.urgent());
        for _ in 0..1_000 {
            assert!(!wake.publish(Kind::Reasoning));
        }
        wake.begin_drain();
        assert!(wake.publish(Kind::Reasoning));
        assert!(!wake.urgent());
        assert!(wake.publish(Kind::Content));
        assert!(wake.urgent());
        assert!(!wake.publish(Kind::Content));
    }

    #[test]
    fn control_promotes_a_waiting_frame_and_each_model_restarts_first_deltas() {
        let wake = RunWake::default();
        wake.publish(Kind::Content);
        wake.begin_drain();
        assert!(wake.publish(Kind::Content));
        assert!(!wake.urgent());
        assert!(wake.publish(Kind::Control));
        assert!(wake.urgent());
        assert!(!wake.publish(Kind::Control));
        wake.begin_drain();
        assert!(wake.publish(Kind::ModelStart));
        wake.begin_drain();
        assert!(wake.publish(Kind::Content));
        assert!(wake.urgent());
    }

    #[test]
    fn enqueue_at_both_drain_boundaries_keeps_a_wake() {
        let wake = RunWake::default();
        assert!(wake.publish(Kind::Content));
        // An enqueue before begin_drain is included in this channel drain.
        assert!(!wake.publish(Kind::Content));
        wake.begin_drain();
        assert!(!wake.pending());
        // An enqueue after begin_drain must reserve a new wake even if it is
        // concurrently consumed by this same channel drain.
        assert!(wake.publish(Kind::Content));
        assert!(wake.pending());
    }
}
