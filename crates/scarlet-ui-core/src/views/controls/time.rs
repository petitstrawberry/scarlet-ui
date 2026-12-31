//! Times of a day and what they are called.

use super::Date;
use super::steady::widest;
use alloc::rc::Rc;
use alloc::string::String;
use core::fmt;

const DAY: u32 = 24 * 60 * 60;

/// A time of a day, to the second, without a time zone.
///
/// ```rust
/// use scarlet_ui_core::Time;
///
/// let late = Time::new(23, 50, 0).unwrap();
/// assert_eq!(late.to_string(), "23:50:00");
/// assert_eq!(late.add_minutes(15), Time::new(0, 5, 0).unwrap());
/// assert!(Time::new(24, 0, 0).is_none());
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time {
    /// Since midnight.
    seconds: u32,
}

impl Time {
    /// The first and the last second of a day.
    pub const MIN: Self = Self { seconds: 0 };
    pub const MAX: Self = Self { seconds: DAY - 1 };

    /// A time, if there is one with these numbers. Hours count from 0 to 23.
    pub fn new(hour: u8, minute: u8, second: u8) -> Option<Self> {
        (hour < 24 && minute < 60 && second < 60).then(|| Self {
            seconds: u32::from(hour) * 3600 + u32::from(minute) * 60 + u32::from(second),
        })
    }

    pub fn hour(self) -> u8 {
        (self.seconds / 3600) as u8
    }

    pub fn minute(self) -> u8 {
        (self.seconds / 60 % 60) as u8
    }

    pub fn second(self) -> u8 {
        (self.seconds % 60) as u8
    }

    /// Seconds since midnight.
    pub fn to_seconds(self) -> u32 {
        self.seconds
    }

    /// The time this many seconds after midnight. It goes around after a day, so
    /// that a Unix time with the offset of the time zone added gives the time.
    pub fn from_seconds(seconds: i64) -> Self {
        Self {
            seconds: seconds.rem_euclid(i64::from(DAY)) as u32,
        }
    }

    /// The time this many minutes later, on the next day after midnight.
    pub fn add_minutes(self, minutes: i32) -> Self {
        Self::from_seconds(i64::from(self.seconds) + i64::from(minutes) * 60)
    }
}

/// As `09:05:00`.
impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (hour, minute, second) = (self.hour(), self.minute(), self.second());
        write!(f, "{hour:02}:{minute:02}:{second:02}")
    }
}

/// A day and a time on it, without a time zone.
///
/// The parts can be bound for controls of their own:
///
/// ```rust
/// use scarlet_ui_core::prelude::*;
///
/// let start = DateTime::new(Date::new(2028, 2, 29).unwrap(), Time::new(9, 30, 0).unwrap());
/// let start = State::new(StateId::new(1), start);
/// let view = HStack::new((
///     DatePicker::new(start.bind(|start| &mut start.date)),
///     TimePicker::new(start.bind(|start| &mut start.time)),
/// ));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    pub date: Date,
    pub time: Time,
}

impl DateTime {
    pub fn new(date: Date, time: Time) -> Self {
        Self { date, time }
    }
}

/// As `2028-02-29 09:05:00`.
impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.date, self.time)
    }
}

/// How a [`TimePicker`](super::TimePicker) writes times and calls their parts.
/// English and with 24 hours unless set.
#[derive(Clone)]
pub struct TimeFormat {
    pub(super) twelve_hour: bool,
    pub(super) periods: [String; 2],
    pub(super) period_first: bool,
    pub(super) names: [String; 4],
    text: Option<Rc<dyn Fn(Time, bool) -> String>>,
}

impl TimeFormat {
    pub fn english() -> Self {
        Self {
            twelve_hour: false,
            periods: ["AM", "PM"].map(String::from),
            period_first: false,
            names: ["Hour", "Minute", "Second", "AM or PM"].map(String::from),
            text: None,
        }
    }

    pub fn japanese() -> Self {
        Self {
            periods: ["午前", "午後"].map(String::from),
            period_first: true,
            names: ["時", "分", "秒", "午前か午後"].map(String::from),
            ..Self::english()
        }
    }

    /// Count twice to 12 instead of once to 24.
    pub fn twelve_hour(mut self, twelve_hour: bool) -> Self {
        self.twelve_hour = twelve_hour;
        self
    }

    /// What the halves of a day are called, and whether that comes before the
    /// time.
    pub fn periods(mut self, morning: &str, afternoon: &str, first: bool) -> Self {
        self.periods = [morning, afternoon].map(String::from);
        self.period_first = first;
        self
    }

    /// What assistive technology calls the hour, the minute, the second and the
    /// half of the day.
    pub fn names(mut self, names: [&str; 4]) -> Self {
        self.names = names.map(String::from);
        self
    }

    /// The text of a time, and whether it should have seconds.
    pub fn text(mut self, text: impl Fn(Time, bool) -> String + 'static) -> Self {
        self.text = Some(Rc::new(text));
        self
    }

    /// Whether both write times in the same way.
    pub(super) fn writes_as(&self, other: &Self, seconds: bool) -> bool {
        let same_text = match (&self.text, &other.text) {
            (None, None) => true,
            // A function that is made anew for each frame often does the same.
            (Some(own), Some(other)) => {
                let times = [0, 9 * 3600 + 5 * 60, 12 * 3600, 23 * 3600 + 59 * 60 + 48];
                Rc::ptr_eq(own, other)
                    || (times.into_iter().map(|at| Time { seconds: at }))
                        .all(|time| own(time, seconds) == other(time, seconds))
            }
            _ => false,
        };
        same_text
            && self.twelve_hour == other.twelve_hour
            && self.period_first == other.period_first
            && self.periods == other.periods
    }

    /// The width of the widest time of a day. The range of a picker does not
    /// count, as it can be another one on the next day.
    pub(super) fn widest_time(&self, seconds: bool, width: &dyn Fn(&str) -> f32) -> f32 {
        let text = |time| self.time_text(time, seconds);
        let time = |hour: u8, minute: u8, second: u8| Time {
            seconds: u32::from(hour) * 3600 + u32::from(minute) * 60 + u32::from(second),
        };
        if self.text.is_none() {
            // Both have two digits for the hour, in each half of the day.
            let noon = [0, 12].map(|hour| time(hour, 0, 0));
            return widest(noon, text, width).map_or(0.0, |(_, room)| room);
        }
        let mut most = 0.0;
        let mut best = Time::MIN;
        let mut take = |times: &mut dyn Iterator<Item = Time>| {
            if let Some((time, room)) = widest(times, text, width) {
                (best, most) = (time, room.max(most));
            }
            best
        };
        // Full hours can have words of their own, such as noon.
        take(&mut (0..24).map(|hour| time(hour, 0, 0)));
        let hour = take(&mut (0..24).map(|hour| time(hour, 58, 0))).hour();
        let minute = take(&mut (0..60).map(|minute| time(hour, minute, 0))).minute();
        if seconds {
            take(&mut (0..60).map(|second| time(hour, minute, second)));
        }
        most
    }

    /// The hour as it is counted.
    pub(super) fn hour_text(&self, hour: u8) -> String {
        if self.twelve_hour {
            alloc::format!("{}", (hour + 11) % 12 + 1)
        } else {
            alloc::format!("{hour:02}")
        }
    }

    pub(super) fn time_text(&self, time: Time, seconds: bool) -> String {
        if let Some(text) = &self.text {
            return text(time, seconds);
        }
        let mut text = alloc::format!("{}:{:02}", self.hour_text(time.hour()), time.minute());
        if seconds {
            text = alloc::format!("{text}:{:02}", time.second());
        }
        if !self.twelve_hour {
            return text;
        }
        let period = &self.periods[usize::from(time.hour() / 12)];
        if self.period_first {
            alloc::format!("{period} {text}")
        } else {
            alloc::format!("{text} {period}")
        }
    }
}

impl Default for TimeFormat {
    fn default() -> Self {
        Self::english()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn times_go_around_and_have_an_order() {
        let time = |hour, minute| Time::new(hour, minute, 0).unwrap();
        assert_eq!(time(0, 5).add_minutes(-10), time(23, 55));
        assert_eq!(time(12, 0).add_minutes(1440 * 3 + 1), time(12, 1));
        assert_eq!(Time::from_seconds(-1), Time::MAX);
        assert!(time(9, 59) < time(10, 0));
        for seconds in 0..DAY {
            let time = Time::from_seconds(i64::from(seconds));
            assert_eq!(
                Time::new(time.hour(), time.minute(), time.second()),
                Some(time)
            );
        }
        assert_eq!(Time::new(1, 60, 0), None);
        assert_eq!(Time::new(1, 0, 60), None);
        let date = Date::new(2028, 2, 29).unwrap();
        let at = DateTime::new(date, time(9, 5));
        assert_eq!(at.to_string(), "2028-02-29 09:05:00");
        assert!(at < DateTime::new(date.add_days(1), Time::MIN));
    }

    #[test]
    fn times_are_written_in_two_ways() {
        let text = |format: &TimeFormat, hour, seconds| {
            format.time_text(Time::new(hour, 5, 9).unwrap(), seconds)
        };
        let day = TimeFormat::english();
        assert_eq!(text(&day, 0, false), "00:05");
        assert_eq!(text(&day, 21, true), "21:05:09");
        let halves = TimeFormat::english().twelve_hour(true);
        assert_eq!(text(&halves, 0, false), "12:05 AM");
        assert_eq!(text(&halves, 12, false), "12:05 PM");
        assert_eq!(text(&halves, 21, true), "9:05:09 PM");
        let japanese = TimeFormat::japanese().twelve_hour(true);
        assert_eq!(text(&japanese, 21, false), "午後 9:05");
        let own = TimeFormat::english().text(|time, _| alloc::format!("{} h", time.hour()));
        assert_eq!(text(&own, 21, false), "21 h");
    }
}
