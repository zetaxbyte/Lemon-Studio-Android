// SPDX-License-Identifier: GPL-3.0-or-later
//! A 60 Hz cadence on the display's timeline, with no extra wait after rendering.

pub const FRAME_NS: i64 = 16_666_667;
const TOLERANCE_NS: i64 = 500_000;

#[derive(Default)]
pub struct Cadence {
    next: Option<i64>,
}

impl Cadence {
    pub fn reset(&mut self) {
        self.next = None;
    }

    pub fn due(&mut self, time_ns: i64) -> bool {
        let next = self.next.get_or_insert(time_ns);
        if time_ns.saturating_add(TOLERANCE_NS) < *next {
            return false;
        }
        // Keep the original phase on 90/120 Hz screens. Skip missed slots after a stall instead of bursting.
        let skipped = time_ns.saturating_add(TOLERANCE_NS).saturating_sub(*next).max(0) / FRAME_NS;
        *next = next.saturating_add((skipped + 1).saturating_mul(FRAME_NS));
        true
    }

    pub fn next(&self) -> i64 {
        self.next.unwrap_or(0)
    }
}
