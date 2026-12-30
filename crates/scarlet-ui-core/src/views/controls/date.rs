//! Days and what they are called.

use super::steady::widest;
use alloc::rc::Rc;
use alloc::string::String;
use core::fmt;

/// A day of the Gregorian calendar, without a time or a time zone.
///
/// ```rust
/// use scarlet_ui_core::Date;
///
/// let leap = Date::new(2028, 2, 29).unwrap();
/// assert_eq!(leap.add_days(1).to_string(), "2028-03-01");
/// assert_eq!(leap.add_months(12).to_string(), "2029-02-28");
/// assert!(Date::new(2027, 2, 29).is_none());
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    year: i32,
    month: u8,
    day: u8,
}

/// Years beyond these are of no use to people, and the sums stay small.
const YEARS: core::ops::RangeInclusive<i32> = -9999..=9999;

impl Date {
    /// A day, if there is one with these numbers. Months and days count from 1.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        let exists = YEARS.contains(&year)
            && (1..=12).contains(&month)
            && (1..=days_in_month(year, month)).contains(&day);
        exists.then_some(Self { year, month, day })
    }

    pub fn year(self) -> i32 {
        self.year
    }

    pub fn month(self) -> u8 {
        self.month
    }

    pub fn day(self) -> u8 {
        self.day
    }

    /// 0 is Sunday and 6 is Saturday.
    pub fn weekday(self) -> u8 {
        // 1970-01-01 was a Thursday.
        (self.to_days() + 4).rem_euclid(7) as u8
    }

    /// Days since 1970-01-01, negative before.
    pub fn to_days(self) -> i32 {
        // Years begin in March here, so that a leap day is the last one.
        let year = self.year - i32::from(self.month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let month = (i32::from(self.month) + 9) % 12;
        let day_of_year = (153 * month + 2) / 5 + i32::from(self.day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }

    /// The day this many days after 1970-01-01. The seconds of a Unix time, with
    /// the offset of the time zone added, divided by 86 400 give today.
    pub fn from_days(days: i32) -> Self {
        let first = Self::first_of(*YEARS.start(), 1).to_days();
        let last = Self::first_of(*YEARS.end(), 12).to_days() + 30;
        let days = days.clamp(first, last) + 719_468;
        let era = days.div_euclid(146_097);
        let day_of_era = days.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * month + 2) / 5 + 1;
        let month = if month < 10 { month + 3 } else { month - 9 };
        let year = year_of_era + era * 400 + i32::from(month <= 2);
        Self {
            year,
            month: month as u8,
            day: day as u8,
        }
    }

    pub fn add_days(self, days: i32) -> Self {
        Self::from_days(self.to_days().saturating_add(days))
    }

    /// The same day in another month, or the last one there if it is shorter.
    pub fn add_months(self, months: i32) -> Self {
        let first = *YEARS.start() * 12;
        let last = *YEARS.end() * 12 + 11;
        let month = self.year * 12 + i32::from(self.month) - 1;
        let month = month.saturating_add(months).clamp(first, last);
        let (year, month) = (month.div_euclid(12), month.rem_euclid(12) as u8 + 1);
        Self {
            year,
            month,
            day: self.day.min(days_in_month(year, month)),
        }
    }

    pub(super) fn first_of(year: i32, month: u8) -> Self {
        Self {
            year,
            month,
            day: 1,
        }
    }
}

/// As `2028-02-29`.
impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

pub(super) fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 31,
    }
}

/// What `date` writes days in, if it is one of the library.
#[derive(Clone, Copy, PartialEq)]
enum Language {
    English,
    Japanese,
}

/// How a [`Calendar`](super::Calendar) and a [`DatePicker`](super::DatePicker)
/// call days and months, English unless set.
#[derive(Clone)]
pub struct CalendarFormat {
    pub(super) first_weekday: u8,
    pub(super) weekdays: [String; 7],
    pub(super) month: Rc<dyn Fn(i32, u8) -> String>,
    pub(super) date: Rc<dyn Fn(Date) -> String>,
    language: Option<Language>,
    pub(super) previous: String,
    pub(super) next: String,
}

impl CalendarFormat {
    pub fn english() -> Self {
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        let name = |month: u8| MONTHS[usize::from(month - 1)];
        Self {
            first_weekday: 1,
            weekdays: ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].map(String::from),
            month: Rc::new(move |year, month| alloc::format!("{} {year}", name(month))),
            date: Rc::new(move |date| {
                alloc::format!("{} {} {}", date.day, &name(date.month)[..3], date.year)
            }),
            language: Some(Language::English),
            previous: String::from("Previous month"),
            next: String::from("Next month"),
        }
    }

    pub fn japanese() -> Self {
        Self {
            first_weekday: 0,
            weekdays: ["日", "月", "火", "水", "木", "金", "土"].map(String::from),
            month: Rc::new(|year, month| alloc::format!("{year}年{month}月")),
            date: Rc::new(|date| alloc::format!("{}年{}月{}日", date.year, date.month, date.day)),
            language: Some(Language::Japanese),
            previous: String::from("前の月"),
            next: String::from("次の月"),
        }
    }

    /// In the language of the user, if it is one of those above and English
    /// otherwise, and with the first day of the week that the system has.
    ///
    /// Call this while a view describes its content, so that it follows when
    /// the user changes these.
    pub fn system() -> Self {
        let preferences = crate::SystemPreferences::current();
        let format = match preferences.language_of(&["en", "ja"]) {
            Some(1) => Self::japanese(),
            _ => Self::english(),
        };
        match preferences.first_weekday {
            Some(day) => format.first_weekday(day),
            None => format,
        }
    }

    /// The day in the first column: 0 is Sunday, 1 is Monday.
    pub fn first_weekday(mut self, day: u8) -> Self {
        self.first_weekday = day % 7;
        self
    }

    /// The titles of the columns, beginning with Sunday.
    pub fn weekdays(mut self, names: [&str; 7]) -> Self {
        self.weekdays = names.map(String::from);
        self
    }

    /// The title of a month, from its year and its number beginning with 1.
    pub fn month(mut self, title: impl Fn(i32, u8) -> String + 'static) -> Self {
        self.month = Rc::new(title);
        self
    }

    /// The chosen day in a date picker, and what assistive technology calls one.
    pub fn date(mut self, text: impl Fn(Date) -> String + 'static) -> Self {
        self.date = Rc::new(text);
        self.language = None;
        self
    }

    /// Whether both write days in the same way.
    pub(super) fn writes_as(&self, other: &Self) -> bool {
        match (self.language, other.language) {
            // A function that is made anew for each frame often does the same.
            (None, None) => {
                let days = [(1, 1), (5, 9), (9, 28), (12, 31)];
                Rc::ptr_eq(&self.date, &other.date)
                    || days.into_iter().all(|(month, day)| {
                        let day = Date {
                            year: 2028,
                            month,
                            day,
                        };
                        (self.date)(day) == (other.date)(day)
                    })
            }
            (own, other) => own == other,
        }
    }

    /// The width of the widest day in years of four digits.
    pub(super) fn widest_date(&self, width: &dyn Fn(&str) -> f32) -> f32 {
        // A leap year.
        let day = |month, day| Date {
            year: 2028,
            month,
            day,
        };
        let text = |date| (self.date)(date);
        // Late in each month and on the same weekday, so that only the names of
        // the months make a difference.
        let months = (1..=12).map(|month| day(month, 28 - day(month, 28).weekday()));
        let Some((month, room)) = widest(months, text, width) else {
            return 0.0;
        };
        if self.language.is_some() {
            return room;
        }
        // The day can be written in words, or with its weekday.
        let days = (1..=days_in_month(month.year, month.month)).map(|at| day(month.month, at));
        widest(days, text, width).map_or(room, |(_, most)| most.max(room))
    }

    /// What assistive technology calls the buttons for other months.
    pub fn month_buttons(mut self, previous: &str, next: &str) -> Self {
        self.previous = previous.into();
        self.next = next.into();
        self
    }
}

impl Default for CalendarFormat {
    fn default() -> Self {
        Self::english()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn every_day_has_a_number_and_a_weekday() {
        assert_eq!(Date::new(1970, 1, 1).unwrap().to_days(), 0);
        assert_eq!(Date::new(2026, 12, 29).unwrap().weekday(), 2);
        assert_eq!(Date::new(1600, 2, 29).unwrap().to_days(), -135_081);
        let mut date = Date::new(-1, 1, 1).unwrap();
        let end = Date::new(2101, 1, 1).unwrap();
        let mut days = date.to_days();
        let mut weekday = date.weekday();
        while date < end {
            assert_eq!(Date::from_days(days), date);
            assert_eq!((date.to_days(), date.weekday()), (days, weekday));
            let next = if date.day < days_in_month(date.year, date.month) {
                Date::new(date.year, date.month, date.day + 1)
            } else if date.month < 12 {
                Date::new(date.year, date.month + 1, 1)
            } else {
                Date::new(date.year + 1, 1, 1)
            };
            date = next.unwrap();
            days += 1;
            weekday = (weekday + 1) % 7;
        }
    }

    #[test]
    fn sums_stay_within_the_calendar() {
        let last = Date::new(9999, 12, 31).unwrap();
        let first = Date::new(-9999, 1, 1).unwrap();
        assert_eq!(last.add_days(1), last);
        assert_eq!(last.add_days(i32::MAX), last);
        assert_eq!(first.add_days(i32::MIN), first);
        assert_eq!(last.add_months(i32::MAX), last);
        assert_eq!(first.add_months(i32::MIN), first);
        let january = Date::new(2027, 1, 31).unwrap();
        assert_eq!(january.add_months(1).to_string(), "2027-02-28");
        assert_eq!(january.add_months(-2).to_string(), "2026-11-30");
        assert_eq!(Date::new(2027, 13, 1), None);
        assert_eq!(Date::new(2027, 0, 1), None);
        assert_eq!(Date::new(2027, 4, 31), None);
    }

    #[test]
    fn the_format_follows_the_system_only_when_asked() {
        let first = |format: CalendarFormat| (format.first_weekday, format.weekdays[0].clone());
        let english = (1, String::from("Su"));
        assert_eq!(first(CalendarFormat::system()), english, "nothing is known");
        crate::update_system_preferences(|preferences| {
            preferences.languages = alloc::vec!["fr-FR".into(), "ja-JP".into()];
            preferences.first_weekday = Some(6);
        });
        assert_eq!(first(CalendarFormat::system()), (6, "日".into()));
        assert_eq!(first(CalendarFormat::default()), english);
        assert_eq!(first(CalendarFormat::japanese()), (0, "日".into()));
    }
}
