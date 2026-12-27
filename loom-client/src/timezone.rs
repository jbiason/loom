//! The timezone that tells which day something belongs to, for the spinners
//! whose services give times in UTC.

use std::{fmt, str::FromStr};

use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

/// Which timezone to use, as the user chose. Loom's and the system's are
/// kept as such, not as what they were then, so their changes are followed.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(try_from = "String", into = "String")]
pub enum Timezone {
    /// The one Loom shows dates in.
    #[default]
    Loom,

    /// The one of the system the spinner runs on.
    System,

    /// Always this one.
    Named(Tz),
}

impl Timezone {
    /// The timezone it stands for now, `loom` being the one Loom says it
    /// uses.
    pub fn current(self, loom: &str) -> Result<Tz, String> {
        match self {
            Self::Loom => parse(loom),
            Self::System => Ok(system()),
            Self::Named(timezone) => Ok(timezone),
        }
    }
}

/// `loom`, `system`, or a timezone's name.
impl FromStr for Timezone {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text {
            "loom" => Ok(Self::Loom),
            "system" => Ok(Self::System),
            name => parse(name).map(Self::Named),
        }
    }
}

impl TryFrom<String> for Timezone {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        text.parse()
    }
}

impl fmt::Display for Timezone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Loom => "loom",
            Self::System => "system",
            Self::Named(timezone) => timezone.name(),
        })
    }
}

impl From<Timezone> for String {
    fn from(timezone: Timezone) -> Self {
        timezone.to_string()
    }
}

/// The timezone with this name.
pub fn parse(name: &str) -> Result<Tz, String> {
    name.parse()
        .map_err(|_| format!("unknown timezone {name:?}; use a name like \"Europe/Berlin\""))
}

/// The system's timezone, or UTC when it can't be found (e.g. in containers
/// without `/etc/localtime`).
pub fn system() -> Tz {
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|name| name.parse().ok())
        .unwrap_or(Tz::UTC)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes() {
        for text in ["loom", "system", "America/Sao_Paulo"] {
            assert_eq!(text.parse::<Timezone>().unwrap().to_string(), text);
        }
        for text in ["", "Loom", "Sao Paulo", "-03:00"] {
            assert!(text.parse::<Timezone>().is_err(), "{text}");
        }
    }

    #[test]
    fn follows_loom_only_when_chosen() {
        let berlin = Timezone::Named(Tz::Europe__Berlin);
        assert_eq!(
            Timezone::Loom.current("America/Sao_Paulo"),
            Ok(Tz::America__Sao_Paulo)
        );
        assert_eq!(berlin.current("America/Sao_Paulo"), Ok(Tz::Europe__Berlin));
        assert!(Timezone::Loom.current("Nowhere").is_err());
        assert_eq!(berlin.current("Nowhere"), Ok(Tz::Europe__Berlin));
    }
}
