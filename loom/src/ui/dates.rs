//! How dates are shown in the web interface.

use chrono::{
    DateTime, Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc,
    format::StrftimeItems,
};
use chrono_tz::Tz;

use crate::config::{self, DisplayConfig};

/// The format of a `datetime-local` input's value, without seconds.
const INPUT_FORMAT: &str = "%Y-%m-%dT%H:%M";

/// Turns stored dates (in UTC) into the text shown on the page, in the
/// configured timezone and formats.
///
/// Built once at startup and shared by every request through the router's
/// context.
pub struct DateFormatter {
    timezone: Tz,
    month_format: String,
    time_format: String,
}

impl TryFrom<DisplayConfig> for DateFormatter {
    type Error = config::Error;

    /// Checks the timezone and the formats. The formats are checked here
    /// because chrono only finds unknown codes (like `%Q`) when writing a
    /// date, and then panics.
    fn try_from(display: DisplayConfig) -> Result<Self, Self::Error> {
        let timezone = display
            .timezone
            .parse()
            .map_err(|_| config::Error::InvalidTimezone(display.timezone))?;

        let month_format = display.month_format;
        if StrftimeItems::new(&month_format).parse().is_err() {
            return Err(config::Error::InvalidMonthFormat(month_format));
        }

        let time_format = display.time_format;
        if StrftimeItems::new(&time_format).parse().is_err() {
            return Err(config::Error::InvalidTimeFormat(time_format));
        }

        Ok(Self {
            timezone,
            month_format,
            time_format,
        })
    }
}

impl DateFormatter {
    /// The configured timezone.
    pub fn timezone(&self) -> Tz {
        self.timezone
    }

    /// The day `date` falls on, in the configured timezone. Entries are
    /// grouped by it, and by its month.
    pub fn local_day(&self, date: &DateTime<Utc>) -> NaiveDate {
        date.with_timezone(&self.timezone).date_naive()
    }

    /// Today, in the configured timezone.
    pub fn today(&self) -> NaiveDate {
        self.local_day(&Utc::now())
    }

    /// When `day` starts and ends (the next day's start) in the configured
    /// timezone, in UTC. `None` only if no time of that day exists there.
    pub fn day_range(&self, day: NaiveDate) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        Some((
            self.day_start(day)?,
            self.day_start(day.checked_add_days(Days::new(1))?)?,
        ))
    }

    /// The first moment of the month `date` falls on (see `local_day`), in
    /// UTC. `None` only if no time of its first day exists there.
    pub fn month_start(&self, date: &DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.day_start(self.local_day(date).with_day(1)?)
    }

    /// The first moment of `day` in the configured timezone, in UTC. Usually
    /// midnight, but where the clocks move forward at midnight that hour is
    /// skipped, and the day starts later.
    fn day_start(&self, day: NaiveDate) -> Option<DateTime<Utc>> {
        (0..24).find_map(|hour| {
            let time = NaiveTime::from_hms_opt(hour, 0, 0)?;
            let start = self
                .timezone
                .from_local_datetime(&day.and_time(time))
                .earliest()?;
            Some(start.with_timezone(&Utc))
        })
    }

    /// The month of `day` (see `local_day`), for its header in the timeline,
    /// e.g. "December 2026".
    pub fn month(&self, day: NaiveDate) -> String {
        day.format(&self.month_format).to_string()
    }

    /// `date` as the value of a `datetime-local` input, in the configured
    /// timezone, e.g. "2026-12-13T22:30" (the input has no seconds).
    pub fn input_value(&self, date: &DateTime<Utc>) -> String {
        date.with_timezone(&self.timezone)
            .format(INPUT_FORMAT)
            .to_string()
    }

    /// Reads the value of a `datetime-local` input, as a time in the
    /// configured timezone, back to UTC.
    ///
    /// `None` if it isn't a valid date and time, or if that time doesn't exist
    /// in the timezone (skipped when the clocks move forward). A time that
    /// happens twice (when they move back) is taken as the first one.
    pub fn parse_input(&self, value: &str) -> Option<DateTime<Utc>> {
        let local = NaiveDateTime::parse_from_str(value, INPUT_FORMAT).ok()?;
        let date = self.timezone.from_local_datetime(&local).earliest()?;
        Some(date.with_timezone(&Utc))
    }

    /// The day of the month of `date`, e.g. "18", for an entry's day column.
    /// Not configurable: the column is sized for a number.
    pub fn day_number(&self, date: &DateTime<Utc>) -> String {
        date.with_timezone(&self.timezone).format("%-d").to_string()
    }

    /// The weekday of `date`, abbreviated, e.g. "Fri", below the day of the
    /// month. Not configurable either.
    pub fn weekday(&self, date: &DateTime<Utc>) -> String {
        date.with_timezone(&self.timezone).format("%a").to_string()
    }

    /// The day and time of `date`, e.g. "2 August 2026, 22:30", for a
    /// date in a sentence.
    pub fn day_and_time(&self, date: &DateTime<Utc>) -> String {
        let day = date.with_timezone(&self.timezone).format("%-d %B %Y");
        format!("{day}, {}", self.time(date))
    }

    /// The time of day of `date`, e.g. "22:30".
    pub fn time(&self, date: &DateTime<Utc>) -> String {
        date.with_timezone(&self.timezone)
            .format(&self.time_format)
            .to_string()
    }
}
