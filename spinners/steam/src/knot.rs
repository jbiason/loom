//! What Loom shows for a day. Nothing here uses the network or the disk.

use std::cmp::Reverse;

use chrono::NaiveDate;
use loom_client::markdown;

use crate::steam::Achievement;

/// A game played in a day.
#[derive(Debug)]
pub struct Game {
    pub name: String,
    pub minutes: u32,

    /// The ones unlocked in that day, from the first.
    pub achievements: Vec<Achievement>,
}

/// The id of the entry in Loom. It only has the day, so that sending it again
/// replaces it.
pub fn id(day: NaiveDate) -> String {
    format!("played-{day}")
}

/// The page with the games of the profile `id`.
pub fn link(id: u64) -> String {
    format!("https://steamcommunity.com/profiles/{id}/games/?tab=recent")
}

/// The games in Markdown, from the most played, each with its time and its
/// achievements.
pub fn text(mut games: Vec<Game>) -> String {
    games.sort_by_cached_key(|game| (Reverse(game.minutes), game.name.to_lowercase()));
    let games: Vec<_> = games.iter().map(game_text).collect();
    games.join("\n\n")
}

/// A game's name and time, and a list of its achievements.
fn game_text(game: &Game) -> String {
    let title = format!("{}: {}", bold(&game.name), duration(game.minutes));
    let achievements = game.achievements.iter().map(|one| {
        let name = bold(&one.name);
        match &one.description {
            Some(description) => format!("\n- 🏆 {name}: {}", markdown::line(description)),
            None => format!("\n- 🏆 {name}"),
        }
    });
    title + &achievements.collect::<String>()
}

/// A name in bold, showing as it is.
fn bold(name: &str) -> String {
    let name = markdown::collapse(name);
    format!("**{}**", markdown::escape(name.trim(), Some('*')))
}

/// A time such as "2h 15min", "2h" or "40min".
fn duration(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}min"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}min"),
    }
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;

    use super::*;

    /// A game without achievements.
    fn game(name: &str, minutes: u32) -> Game {
        Game {
            name: name.to_owned(),
            minutes,
            achievements: Vec::new(),
        }
    }

    /// An achievement, with its description if it has one.
    fn achievement(name: &str, description: Option<&str>) -> Achievement {
        Achievement {
            name: name.to_owned(),
            description: description.map(str::to_owned),
            at: DateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn writes_a_day() {
        let mut nanny = game("No Nanny's Sky", 135);
        nanny.achievements = vec![
            achievement("Day One", Some("Get hired.")),
            achievement("Bedtime", None),
        ];
        let games = vec![
            game("call of Duty Free", 40),
            nanny,
            game("Baldur's Garage 3", 40),
        ];
        assert_eq!(
            text(games),
            "**No Nanny's Sky**: 2h 15min\n\
             - 🏆 **Day One**: Get hired.\n\
             - 🏆 **Bedtime**\n\
             \n\
             **Baldur's Garage 3**: 40min\n\
             \n\
             **call of Duty Free**: 40min"
        );
    }

    #[test]
    fn writes_times() {
        for (minutes, text) in [(1, "1min"), (59, "59min"), (60, "1h"), (61, "1h 1min")] {
            assert_eq!(duration(minutes), text);
        }
        assert_eq!(duration(25 * 60), "25h");
    }

    #[test]
    fn escapes_names() {
        let mut stars = game(" *Star*  Nanny ", 5);
        stars.achievements = vec![achievement("[1]", Some("Reach\n# 1"))];
        assert_eq!(
            text(vec![stars]),
            "**\\*Star\\* Nanny**: 5min\n- 🏆 **\\[1\\]**: Reach # 1"
        );
    }
}
