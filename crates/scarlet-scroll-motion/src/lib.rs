//! Device-independent velocity estimation and deceleration for scroll owners.
//!
//! The caller owns gesture recognition, scroll targets, bounds, and animation
//! scheduling. This crate only converts timestamped motion into velocity and
//! integrates post-release movement, so any Scarlet client can share its feel.

#![no_std]

use core::time::Duration;

const SAMPLE_WINDOW_NS: u64 = 100_000_000;
const RELEASE_IDLE_NS: u64 = 80_000_000;
const MIN_SAMPLE_SPAN_NS: u64 = 8_000_000;
const MIN_FLING_SPEED: f32 = 80.0;
const MAX_FLING_SPEED: f32 = 4_500.0;
/// Motion is in whole pixels. Any slower, it would stand still in some of the
/// frames of a display with 60 frames per second.
const STOP_SPEED: f32 = 60.0;
const DECAY_SECONDS: f32 = 0.34;
const MAX_FLING_SECONDS: f32 = 2.0;
const SAMPLE_CAPACITY: usize = 8;

// How the notches of a wheel feel.

/// How long the content is on its way after the last notch.
const GLIDE_TIME: Duration = Duration::from_millis(200);
/// How far into that time a notch begins, so that the frame that answers it shows
/// some of the way already. The time since the frame before mostly counts too.
const GLIDE_HEAD_START: Duration = Duration::from_millis(8);
/// How early most of the way is behind. What is left of it is what is left of the
/// time to the power of this: 1 is an even speed, and more is a faster start.
const GLIDE_POWER: f32 = 3.0;
/// How much may be left of the way for a notch the other way to go back from
/// where the way ends, as a part of that notch. If more is left, the content turns
/// around where it is. One notch and one back always end where they began.
const GLIDE_TURN: f32 = 0.9;

#[derive(Clone, Copy, Default)]
struct Sample {
    time_ns: u64,
    x: f32,
    y: f32,
}

/// Keeps a short history of the physical contact that owns a scroll gesture.
pub struct ScrollVelocityTracker {
    samples: [Sample; SAMPLE_CAPACITY],
    len: usize,
}

impl ScrollVelocityTracker {
    /// Start tracking one physical contact at a monotonic timestamp.
    pub fn new(time_ns: u64, x: f32, y: f32) -> Self {
        let mut tracker = Self {
            samples: [Sample::default(); SAMPLE_CAPACITY],
            len: 0,
        };
        tracker.observe(time_ns, x, y);
        tracker
    }

    /// Record a contact position in logical pixels.
    pub fn observe(&mut self, time_ns: u64, x: f32, y: f32) {
        let sample = Sample { time_ns, x, y };
        if self.len > 0 {
            let last = self.samples[self.len - 1];
            if time_ns < last.time_ns {
                self.len = 0;
            } else if time_ns == last.time_ns {
                self.samples[self.len - 1] = sample;
                return;
            }
        }
        if self.len == SAMPLE_CAPACITY {
            self.samples.copy_within(1..SAMPLE_CAPACITY, 0);
            self.len -= 1;
        }
        self.samples[self.len] = sample;
        self.len += 1;
        while self.len > 1 && time_ns.saturating_sub(self.samples[0].time_ns) > SAMPLE_WINDOW_NS {
            self.samples.copy_within(1..self.len, 0);
            self.len -= 1;
        }
    }

    /// Return contact velocity in logical pixels per second at release.
    pub fn release_velocity(&mut self, time_ns: u64, x: f32, y: f32) -> Option<(f32, f32)> {
        let last = self.samples.get(self.len.checked_sub(1)?)?;
        if time_ns < last.time_ns || time_ns - last.time_ns > RELEASE_IDLE_NS {
            return None;
        }
        if last.x != x || last.y != y {
            self.observe(time_ns, x, y);
        }
        let latest = self.samples[self.len - 1];
        let oldest = self.samples[0];
        let elapsed_ns = latest.time_ns.saturating_sub(oldest.time_ns);
        if elapsed_ns < MIN_SAMPLE_SPAN_NS {
            return None;
        }
        let seconds = elapsed_ns as f32 / 1_000_000_000.0;
        let vx = (latest.x - oldest.x) / seconds;
        let vy = (latest.y - oldest.y) / seconds;
        let speed = libm::sqrtf(vx * vx + vy * vy);
        if !speed.is_finite() || speed < MIN_FLING_SPEED {
            return None;
        }
        let scale = (MAX_FLING_SPEED / speed).min(1.0);
        Some((vx * scale, vy * scale))
    }
}

/// Reusable scroll momentum integrator. Its deltas use the contact's direction.
pub struct ScrollMomentum {
    vx: f32,
    vy: f32,
    fractional_x: f32,
    fractional_y: f32,
    elapsed_seconds: f32,
}

impl ScrollMomentum {
    /// Begin deceleration from logical pixels per second.
    pub fn new(vx: f32, vy: f32) -> Self {
        Self {
            vx,
            vy,
            fractional_x: 0.0,
            fractional_y: 0.0,
            elapsed_seconds: 0.0,
        }
    }

    /// Integrate one frame and report a whole-pixel delta plus whether motion remains.
    pub fn advance(&mut self, elapsed: Duration) -> (i32, i32, bool) {
        let seconds = elapsed
            .as_secs_f32()
            .min(MAX_FLING_SECONDS - self.elapsed_seconds);
        if seconds <= 0.0 {
            return (0, 0, self.is_active());
        }
        self.elapsed_seconds += seconds;
        let decay = libm::expf(-seconds / DECAY_SECONDS);
        let distance = DECAY_SECONDS * (1.0 - decay);
        self.fractional_x += self.vx * distance;
        self.fractional_y += self.vy * distance;
        self.vx *= decay;
        self.vy *= decay;
        let dx = libm::truncf(self.fractional_x) as i32;
        let dy = libm::truncf(self.fractional_y) as i32;
        self.fractional_x -= dx as f32;
        self.fractional_y -= dy as f32;
        (dx, dy, self.is_active())
    }

    fn is_active(&self) -> bool {
        self.elapsed_seconds < MAX_FLING_SECONDS
            && libm::sqrtf(self.vx * self.vx + self.vy * self.vy) >= STOP_SPEED
    }
}

/// The way that content has left to where the notches of a wheel sent it.
///
/// The caller moves its target by whole notches at once and shows the content this
/// far before it, so no notch gets lost or waits for another.
#[derive(Clone, Copy, Default)]
pub struct WheelGlide {
    /// What was left at the last notch.
    way: [f32; 2],
    elapsed: Duration,
}

impl WheelGlide {
    /// Whether any of the way is left.
    pub fn is_active(&self) -> bool {
        self.way != [0.0; 2]
    }

    /// The way that is left on both axes.
    pub fn left(&self) -> [f32; 2] {
        if !self.is_active() {
            return [0.0; 2];
        }
        let time = 1.0 - self.elapsed.as_secs_f32() / GLIDE_TIME.as_secs_f32();
        let part = libm::powf(time.max(0.0), GLIDE_POWER);
        self.way.map(|way| way * part)
    }

    /// What to leave out of the way for this notch. One the other way must not wait
    /// until all before it have been shown.
    pub fn cut_for(&self, notch: [f32; 2]) -> [f32; 2] {
        let left = self.left();
        core::array::from_fn(|axis| {
            let turns = left[axis] * notch[axis] < 0.0;
            if turns && left[axis].abs() > notch[axis].abs() * GLIDE_TURN {
                left[axis]
            } else {
                0.0
            }
        })
    }

    /// Begin at a notch, with all that is left of the way now.
    pub fn start(&mut self, left: [f32; 2]) {
        self.way = left;
        self.elapsed = GLIDE_HEAD_START;
    }

    /// Go on by the time since the frame before.
    pub fn advance(&mut self, elapsed: Duration) {
        self.elapsed = self.elapsed.saturating_add(elapsed);
        if self.elapsed >= GLIDE_TIME {
            self.stop();
        }
    }

    /// Be there.
    pub fn stop(&mut self) {
        self.way = [0.0; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_before_release_does_not_fling() {
        let mut tracker = ScrollVelocityTracker::new(1, 0.0, 0.0);
        tracker.observe(21_000_001, 0.0, -80.0);
        assert!(tracker.release_velocity(121_000_001, 0.0, -80.0).is_none());
    }

    #[test]
    fn deceleration_is_stable_across_frame_splits() {
        let mut one = ScrollMomentum::new(1_200.0, -300.0);
        let mut split = ScrollMomentum::new(1_200.0, -300.0);
        let (whole_x, whole_y, _) = one.advance(Duration::from_millis(32));
        let (first_x, first_y, _) = split.advance(Duration::from_millis(16));
        let (second_x, second_y, _) = split.advance(Duration::from_millis(16));
        assert!((whole_x - first_x - second_x).abs() <= 1);
        assert!((whole_y - first_y - second_y).abs() <= 1);
    }

    #[test]
    fn a_frame_without_time_changes_nothing() {
        let mut fling = ScrollMomentum::new(0.0, 1_200.0);
        let mut same = ScrollMomentum::new(0.0, 1_200.0);
        assert_eq!(fling.advance(Duration::ZERO), (0, 0, true));
        assert_eq!(fling.advance(FRAME), same.advance(FRAME));
        let mut glide = WheelGlide::default();
        glide.start([0.0, 40.0]);
        let left = glide.left();
        glide.advance(Duration::ZERO);
        assert_eq!(glide.left(), left);
        assert!(glide.is_active());
    }

    #[test]
    fn a_fling_moves_in_every_frame_until_it_stops() {
        let mut fling = ScrollMomentum::new(0.0, 1_200.0);
        let mut distance = 0;
        loop {
            let (_, step, is_active) = fling.advance(Duration::from_micros(16_667));
            distance += step;
            if !is_active {
                break;
            }
            assert!(step > 0, "still after {distance}");
        }
        assert!((380..=408).contains(&distance), "{distance}");
    }

    const FRAME: Duration = Duration::from_micros(16_667);

    #[test]
    fn a_notch_shows_at_once_and_is_soon_there() {
        let mut glide = WheelGlide::default();
        assert!(!glide.is_active());
        glide.start([0.0, 120.0]);
        let mut left = glide.left()[1];
        assert!((80.0..115.0).contains(&left), "{left} in the first frame");
        let mut frames = 1;
        while glide.is_active() {
            glide.advance(FRAME);
            assert!(glide.left()[1] < left, "it never stands still");
            left = glide.left()[1];
            frames += 1;
            if frames == 6 {
                assert!(left < 24.0, "{left} after 100 ms");
            }
        }
        assert!(frames <= 13, "{frames} frames");
        assert_eq!(glide.left(), [0.0; 2]);
    }

    #[test]
    fn a_glide_is_the_same_at_any_frame_rate() {
        let (mut one, mut split) = (WheelGlide::default(), WheelGlide::default());
        one.start([0.0, 120.0]);
        split.start([0.0, 120.0]);
        one.advance(Duration::from_millis(48));
        for _ in 0..12 {
            split.advance(Duration::from_millis(4));
        }
        assert!((one.left()[1] - split.left()[1]).abs() < 0.001);
    }

    #[test]
    fn a_notch_the_other_way_turns_around_and_keeps_the_distance_if_it_can() {
        let mut glide = WheelGlide::default();
        // One and one back is nothing, however soon.
        glide.start([0.0, 120.0]);
        assert_eq!(glide.cut_for([0.0, -120.0]), [0.0; 2]);
        assert!(glide.left()[1] < 120.0, "it turns around still");
        assert_eq!(glide.cut_for([-120.0, 120.0]), [0.0; 2]);
        // After many quick ones it goes back from where it is.
        glide.start([0.0, 600.0]);
        assert_eq!(glide.cut_for([0.0, -120.0]), glide.left());
        glide.stop();
        assert_eq!(glide.cut_for([0.0, -120.0]), [0.0; 2]);
    }
}
