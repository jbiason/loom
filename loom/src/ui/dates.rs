//! How dates are shown in the web interface.

use chrono::{DateTime, Utc, format::StrftimeItems};
use chrono_tz::Tz;

use crate::config::{self, DisplayConfig};

/// Turns stored dates (in UTC) into the text shown on the page, in the
/// configured timezone and format.
///
/// Built once at startup and shared by every request through the router's
/// context.
pub struct DateFormatter {
    timezone: Tz,
    format: String,
}

impl TryFrom<DisplayConfig> for DateFormatter {
    type Error = config::Error;

    /// Checks the timezone and the format. The format is checked here
    /// because chrono only finds unknown codes (like `%Q`) when writing a
    /// date, and then panics.
    fn try_from(display: DisplayConfig) -> Result<Self, Self::Error> {
        let timezone = display
            .timezone
            .parse()
            .map_err(|_| config::Error::InvalidTimezone(display.timezone))?;

        let format = display.date_format;
        if StrftimeItems::new(&format).parse().is_err() {
            return Err(config::Error::InvalidDateFormat(format));
        }

        Ok(Self { timezone, format })
    }
}

impl DateFormatter {
    /// The day `date` falls on, e.g. "Sun, 13 Dec 2026".
    pub fn day(&self, date: &DateTime<Utc>) -> String {
        date.with_timezone(&self.timezone)
            .format(&self.format)
            .to_string()
    }
}
