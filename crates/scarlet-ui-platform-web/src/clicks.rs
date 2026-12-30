//! Counts the clicks at one place, shared with host tests. `PointerEvent` has
//! no count, and `click` comes too late for a press.

const MAX_PAUSE_MS: f64 = 500.0;
const MAX_DISTANCE: f32 = 5.0;

#[derive(Clone, Copy, Default)]
pub(crate) struct Clicks {
    /// The button, the place, the time and the count of the last press.
    last: Option<(i16, f32, f32, f64, u8)>,
}

impl Clicks {
    pub(crate) fn press(&mut self, button: i16, x: f32, y: f32, time_ms: f64) -> u8 {
        let count = match self.last {
            Some((last_button, last_x, last_y, last_time, count))
                if last_button == button
                    && (x - last_x).abs() <= MAX_DISTANCE
                    && (y - last_y).abs() <= MAX_DISTANCE
                    && time_ms - last_time <= MAX_PAUSE_MS =>
            {
                count.saturating_add(1)
            }
            _ => 1,
        };
        self.last = Some((button, x, y, time_ms, count));
        count
    }

    /// The count of the press that this release ends.
    pub(crate) fn release(&self, button: i16) -> u8 {
        self.last
            .filter(|last| last.0 == button)
            .map_or(1, |last| last.4)
    }

    pub(crate) fn cancel(&mut self) {
        self.last = None;
    }
}
