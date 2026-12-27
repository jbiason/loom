//! Steam's Web API, with the user's own key.
//!
//! The key goes in the address of each request, so addresses must never show
//! in the log or in errors.

use std::error::Error as _;

use chrono::{DateTime, Utc};
use loom_client::reqwest::{self, StatusCode, Url, blocking::Client, redirect};
use serde::{Deserialize, de::DeserializeOwned};

const API: &str = "https://api.steampowered.com";

/// What `ResolveVanityURL` answers in `success` when it found the profile.
const FOUND: u32 = 1;

/// What the page that refuses a wrong key has. Without it, the same status may
/// only be for now.
const WRONG_KEY: &str = "key=";

/// How many digits the number of a profile has. A name can be all digits too,
/// but not that many are expected in one.
const ID_DIGITS: usize = 17;

/// Why a request to Steam failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// It didn't answer, or not in full.
    #[error("can't reach Steam: {0}")]
    Unreachable(String),
    #[error("wrong or revoked Steam API key")]
    WrongKey,

    /// It answered with an error. `429` is for too many requests.
    #[error("Steam answered {0}")]
    Refused(StatusCode),

    #[error("Steam doesn't know that profile")]
    NoProfile,

    /// It answered with no games at all. It does that for a wrong key too, in
    /// this method, so it can't be told from an account without any.
    #[error("Steam tells no games played")]
    NoPlaytimes,

    /// It answered with something that can't be read.
    #[error("can't understand Steam's answer: {0}")]
    Unreadable(#[from] serde_json::Error),
}

/// How the user gave their profile.
#[derive(Debug, PartialEq)]
pub enum Profile {
    /// By its number.
    Id(u64),

    /// By the name chosen for its address, which Steam knows the number of.
    Name(String),
}

/// A game, as Steam names it.
#[derive(Debug, Deserialize, PartialEq)]
pub struct Game {
    #[serde(rename = "appid")]
    pub id: u32,
    pub name: Option<String>,
}

/// A user, as their profile shows them.
#[derive(Debug, PartialEq)]
pub struct User {
    pub name: String,

    /// The game open now. Games that aren't from Steam don't count.
    pub playing: Option<u32>,
}

/// How long a game was played, ever.
#[derive(Clone, Debug, PartialEq)]
pub struct Playtime {
    /// The game's number.
    pub id: u32,
    pub minutes: u32,

    /// When it was last closed.
    pub closed: DateTime<Utc>,
}

/// An achievement that was unlocked.
#[derive(Clone, Debug, PartialEq)]
pub struct Achievement {
    pub name: String,

    /// The ones that games keep secret may not have it.
    pub description: Option<String>,

    /// When it was unlocked.
    pub at: DateTime<Utc>,
}

/// What Steam wraps most answers in.
#[derive(Deserialize)]
struct Answer<T> {
    response: T,
}

/// What `ResolveVanityURL` answers.
#[derive(Deserialize)]
struct Resolved {
    success: u32,
    steamid: Option<String>,
}

/// What `GetPlayerSummaries` answers. A profile that doesn't exist isn't in
/// it.
#[derive(Deserialize)]
struct Players {
    players: Vec<Player>,
}

/// A user's profile.
#[derive(Deserialize)]
struct Player {
    personaname: String,

    /// The number of the game open now, if any. The ones that aren't from
    /// Steam have much larger numbers than a game's.
    gameid: Option<String>,
}

/// What `ClientGetLastPlayedTimes` answers.
#[derive(Deserialize)]
struct LastPlayed {
    #[serde(default)]
    games: Vec<GameTimes>,
}

/// A game in `ClientGetLastPlayedTimes`. There's more in each, such as the time
/// played on each system.
#[derive(Deserialize)]
struct GameTimes {
    appid: u32,

    /// In minutes.
    #[serde(default)]
    playtime_forever: u32,

    /// In seconds since 1970.
    #[serde(default)]
    last_playtime: i64,
}

/// What `GetPlayerAchievements` answers.
#[derive(Deserialize)]
struct Stats {
    playerstats: Achievements,
}

/// The achievements of a game, unlocked or not. Some games have none.
#[derive(Deserialize)]
struct Achievements {
    #[serde(default)]
    achievements: Vec<GameAchievement>,
}

/// An achievement in `GetPlayerAchievements`.
#[derive(Deserialize)]
struct GameAchievement {
    /// The name that the game's code has for it.
    apiname: String,

    /// 1 if it was unlocked.
    achieved: u32,

    /// In seconds since 1970.
    #[serde(default)]
    unlocktime: i64,
    name: Option<String>,
    description: Option<String>,
}

/// What `GetRecentlyPlayedGames` and `GetOwnedGames` answer. Without any games, or if the
/// profile hides them, the list is missing.
#[derive(Deserialize)]
struct Games {
    #[serde(default)]
    games: Vec<Game>,
}

/// Steam's API, with the key in every request.
pub struct Steam {
    client: Client,
    key: String,
}

impl Steam {
    /// The API, with the user's `key`. Nothing is sent yet.
    pub fn new(key: &str) -> Self {
        let client = loom_client::http_client()
            // The API has none, and following one would tell the other server
            // the address this came from, with the key.
            .redirect(redirect::Policy::none())
            .build()
            .expect("the client's settings are valid");
        Self {
            client,
            key: key.to_owned(),
        }
    }

    /// The number of `profile`. If that's how it was given, it's returned as it
    /// is, without asking Steam.
    pub fn id(&self, profile: &Profile) -> Result<u64, Error> {
        let name = match profile {
            Profile::Id(id) => return Ok(*id),
            Profile::Name(name) => name,
        };
        let answer = self.get("ISteamUser/ResolveVanityURL/v1/", &[("vanityurl", name)])?;
        found(answer).ok_or(Error::NoProfile)
    }

    /// The user with the profile `id`. It also checks the key.
    pub fn user(&self, id: u64) -> Result<User, Error> {
        let id = id.to_string();
        let answer: Answer<Players> =
            self.get("ISteamUser/GetPlayerSummaries/v2/", &[("steamids", &id)])?;
        user(answer).ok_or(Error::NoProfile)
    }

    /// How long each game was played, ever, by the key's owner. Steam's own
    /// programs use this method, which isn't documented. Having none is an
    /// error: noting that would make every game look new later.
    pub fn playtimes(&self) -> Result<Vec<Playtime>, Error> {
        let answer = self.get(
            "IPlayerService/ClientGetLastPlayedTimes/v1/",
            &[("min_last_played", "0")],
        )?;
        let playtimes = playtimes(answer);
        if playtimes.is_empty() {
            return Err(Error::NoPlaytimes);
        }
        Ok(playtimes)
    }

    /// The games that `id` played in the last two weeks, from the most played
    /// in them.
    pub fn recent(&self, id: u64) -> Result<Vec<Game>, Error> {
        let id = id.to_string();
        let answer: Answer<Games> = self.get(
            "IPlayerService/GetRecentlyPlayedGames/v1/",
            &[("steamid", &id)],
        )?;
        Ok(answer.response.games)
    }

    /// The games that `id` has. Some that were played aren't there, such as the
    /// ones someone else shares.
    pub fn owned(&self, id: u64) -> Result<Vec<Game>, Error> {
        let id = id.to_string();
        let answer: Answer<Games> = self.get(
            "IPlayerService/GetOwnedGames/v1/",
            &[
                ("steamid", &id),
                ("include_appinfo", "1"),
                ("include_played_free_games", "1"),
            ],
        )?;
        Ok(answer.response.games)
    }

    /// The achievements that `id` unlocked in a game, from the first. There are
    /// none if the game has none, or if Steam refuses to tell, as it does for a
    /// game marked as private.
    pub fn achievements(&self, id: u64, game: u32) -> Result<Vec<Achievement>, Error> {
        let (id, number) = (id.to_string(), game.to_string());
        let (status, body) = self.ask(
            "ISteamUserStats/GetPlayerAchievements/v1/",
            &[("steamid", &id), ("appid", &number), ("l", "english")],
        )?;
        match status {
            StatusCode::TOO_MANY_REQUESTS => Err(Error::Refused(status)),
            status if status.is_client_error() => {
                tracing::debug!(game, %status, "Steam tells no achievements");
                Ok(Vec::new())
            }
            status if !status.is_success() => Err(Error::Refused(status)),
            _ => Ok(unlocked(serde_json::from_str(&body)?)),
        }
    }

    /// Calls a method of the API, and reads its answer.
    fn get<T: DeserializeOwned>(
        &self,
        method: &str,
        parameters: &[(&str, &str)],
    ) -> Result<T, Error> {
        let (status, body) = self.ask(method, parameters)?;
        if status.is_success() {
            return Ok(serde_json::from_str(&body)?);
        }
        Err(refused(status, &body))
    }

    /// Calls a method of the API, and returns its answer, whatever it is.
    fn ask(
        &self,
        method: &str,
        parameters: &[(&str, &str)],
    ) -> Result<(StatusCode, String), Error> {
        let mut url = Url::parse(API).expect("the address is valid");
        url.set_path(method);
        url.query_pairs_mut()
            .append_pair("key", &self.key)
            .extend_pairs(parameters);
        let response = self.client.get(url).send().map_err(unreachable)?;
        let status = response.status();
        let body = response.text().map_err(unreachable)?;
        tracing::debug!(method, %status, bytes = body.len(), "Asked Steam");
        Ok((status, body))
    }
}

/// The error for an answer that has one.
fn refused(status: StatusCode, body: &str) -> Error {
    let login = matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN);
    if login && body.contains(WRONG_KEY) {
        Error::WrongKey
    } else {
        Error::Refused(status)
    }
}

/// The achievements unlocked in an answer of `GetPlayerAchievements`, from the
/// first.
fn unlocked(answer: Stats) -> Vec<Achievement> {
    let all = answer.playerstats.achievements.into_iter();
    let mut unlocked: Vec<_> = all
        .filter(|one| one.achieved == 1)
        .map(|one| Achievement {
            name: filled(one.name).unwrap_or(one.apiname),
            description: filled(one.description),
            at: DateTime::from_timestamp(one.unlocktime, 0).unwrap_or_default(),
        })
        .collect();
    unlocked.sort_by_key(|one| one.at);
    unlocked
}

/// A text that isn't blank.
fn filled(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty())
}

/// The user in an answer of `GetPlayerSummaries`, if there's one.
fn user(answer: Answer<Players>) -> Option<User> {
    let player = answer.response.players.into_iter().next()?;
    Some(User {
        name: player.personaname,
        playing: player.gameid.and_then(|id| id.parse().ok()),
    })
}

/// The games in an answer of `ClientGetLastPlayedTimes`.
fn playtimes(answer: Answer<LastPlayed>) -> Vec<Playtime> {
    let games = answer.response.games.into_iter();
    let playtimes = games.map(|game| Playtime {
        id: game.appid,
        minutes: game.playtime_forever,
        closed: DateTime::from_timestamp(game.last_playtime, 0).unwrap_or_default(),
    });
    playtimes.collect()
}

/// The number in an answer of `ResolveVanityURL`, if it found the profile.
fn found(answer: Answer<Resolved>) -> Option<u64> {
    let Resolved { success, steamid } = answer.response;
    steamid.filter(|_| success == FOUND)?.parse().ok()
}

/// The error for a request that got no answer that can be read. `reqwest`'s
/// message only says that it failed; what happened (a name not found, a bad
/// certificate) is in the errors behind it. It also has the address, which is
/// left out, as it has the key.
fn unreachable(error: reqwest::Error) -> Error {
    let error = error.without_url();
    let mut reason = error.source();
    while let Some(next) = reason.and_then(|error| error.source()) {
        reason = Some(next);
    }
    Error::Unreachable(reason.map_or_else(|| error.to_string(), |reason| reason.to_string()))
}

/// Reads a profile as the user gives it: its address, or only the number or
/// the name at its end.
pub fn parse_profile(answer: &str) -> Result<Profile, String> {
    let invalid = || format!("{answer:?} isn't a Steam profile");
    let (_, address) = answer.split_once("://").unwrap_or(("", answer));
    let mut parts = address
        .split(['/', '?', '#'])
        .filter(|part| !part.is_empty());
    let first = parts.next().ok_or_else(invalid)?;
    // Without a site, it's only the end of the address.
    if !first.contains('.') {
        return match parts.next() {
            None if first.len() == ID_DIGITS => {
                Ok(first.parse().map_or_else(|_| named(first), Profile::Id))
            }
            None => Ok(named(first)),
            Some(_) => Err(invalid()),
        };
    }
    if !matches!(first, "steamcommunity.com" | "www.steamcommunity.com") {
        return Err(invalid());
    }
    match (parts.next(), parts.next()) {
        (Some("profiles"), Some(id)) => id.parse().map(Profile::Id).map_err(|_| invalid()),
        (Some("id"), Some(name)) => Ok(named(name)),
        _ => Err(invalid()),
    }
}

/// A profile given by its name.
fn named(name: &str) -> Profile {
    Profile::Name(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: u64 = 76_561_197_960_265_729;

    #[test]
    fn reads_profiles() {
        for answer in [
            "76561197960265729",
            "https://steamcommunity.com/profiles/76561197960265729",
            "steamcommunity.com/profiles/76561197960265729/games/?tab=all",
        ] {
            assert_eq!(parse_profile(answer), Ok(Profile::Id(ID)), "{answer}");
        }
        for answer in [
            "nanny",
            "https://steamcommunity.com/id/nanny/",
            "http://www.steamcommunity.com/id/nanny?l=english",
        ] {
            assert_eq!(parse_profile(answer), Ok(named("nanny")), "{answer}");
        }
        assert_eq!(parse_profile("2048"), Ok(named("2048")));
        for answer in [
            "",
            "https://",
            "id/nanny",
            "https://steamcommunity.com/",
            "https://steamcommunity.com/id/",
            "https://steamcommunity.com/profiles/nanny",
            "https://example.com/id/nanny",
        ] {
            assert!(parse_profile(answer).is_err(), "{answer}");
        }
    }

    #[test]
    fn reads_the_number_of_a_name() {
        let read = |json| found(serde_json::from_str(json).unwrap());
        assert_eq!(
            read(r#"{"response": {"steamid": "76561197960265729", "success": 1}}"#),
            Some(ID)
        );
        assert_eq!(
            read(r#"{"response": {"success": 42, "message": "No match"}}"#),
            None
        );
    }

    #[test]
    fn reads_games() {
        let read = |json| -> Vec<Game> {
            let answer: Answer<Games> = serde_json::from_str(json).unwrap();
            answer.response.games
        };
        let games = read(
            r#"{"response": {"total_count": 2, "games": [
                {"appid": 10, "name": "No Nanny's Sky", "playtime_2weeks": 90},
                {"appid": 20, "playtime_2weeks": 5}
            ]}}"#,
        );
        let names: Vec<_> = games.iter().map(|game| game.name.as_deref()).collect();
        assert_eq!(names, [Some("No Nanny's Sky"), None]);
        assert!(read(r#"{"response": {"total_count": 0}}"#).is_empty());
        assert!(read(r#"{"response": {}}"#).is_empty());
    }

    #[test]
    fn reads_users() {
        let read = |json| user(serde_json::from_str(json).unwrap());
        let playing = |json| read(json).unwrap().playing;
        assert_eq!(read(r#"{"response": {"players": []}}"#), None);
        assert_eq!(
            read(r#"{"response": {"players": [{"personaname": "Nanny", "gameid": "10"}]}}"#),
            Some(User {
                name: "Nanny".to_owned(),
                playing: Some(10),
            })
        );
        for json in [
            r#"{"response": {"players": [{"personaname": "Nanny"}]}}"#,
            // Not from Steam.
            r#"{"response": {"players": [
                {"personaname": "Nanny", "gameid": "15190414816125648896"}
            ]}}"#,
        ] {
            assert_eq!(playing(json), None);
        }
    }

    #[test]
    fn reads_playtimes() {
        let read = |json| playtimes(serde_json::from_str(json).unwrap());
        let games = read(
            r#"{"response": {"games": [
                {"appid": 10, "last_playtime": 1798387200, "playtime_2weeks": 90,
                 "playtime_forever": 600, "first_playtime": 1700000000},
                {"appid": 20}
            ]}}"#,
        );
        assert_eq!(games.len(), 2);
        assert_eq!((games[0].id, games[0].minutes), (10, 600));
        assert_eq!(games[0].closed.to_rfc3339(), "2026-12-27T16:00:00+00:00");
        assert_eq!(games[1].minutes, 0);
        assert!(read(r#"{"response": {}}"#).is_empty());
    }

    #[test]
    fn reads_the_achievements_unlocked() {
        let read = |json| unlocked(serde_json::from_str(json).unwrap());
        let achievements = read(
            r#"{"playerstats": {"gameName": "No Nanny's Sky", "success": true, "achievements": [
                {"apiname": "A", "achieved": 1, "unlocktime": 1798387260,
                 "name": "Bedtime", "description": ""},
                {"apiname": "B", "achieved": 0, "unlocktime": 0,
                 "name": "Overtime", "description": "Work late."},
                {"apiname": "C", "achieved": 1, "unlocktime": 1798387200,
                 "name": "Day One", "description": "Get hired."},
                {"apiname": "D", "achieved": 1, "unlocktime": 1798387320}
            ]}}"#,
        );
        let texts: Vec<_> = achievements
            .iter()
            .map(|one| (one.name.as_str(), one.description.as_deref()))
            .collect();
        assert_eq!(
            texts,
            [
                ("Day One", Some("Get hired.")),
                ("Bedtime", None),
                ("D", None)
            ]
        );
        assert!(read(r#"{"playerstats": {"success": true}}"#).is_empty());
    }

    #[test]
    fn tells_a_wrong_key_from_other_errors() {
        let page = "<h1>Forbidden</h1>Access is denied. Retrying will not help. \
                    Please verify your <pre>key=</pre> parameter.";
        let forbidden = StatusCode::FORBIDDEN;
        assert!(matches!(refused(forbidden, page), Error::WrongKey));
        assert!(matches!(
            refused(forbidden, "<h1>Access Denied</h1>"),
            Error::Refused(_)
        ));
        let down = StatusCode::SERVICE_UNAVAILABLE;
        assert!(matches!(refused(down, "key="), Error::Refused(_)));
    }

    #[test]
    fn errors_do_not_have_the_key() {
        // Nothing listens on that port.
        let error = loom_client::http_client()
            .build()
            .unwrap()
            .get("http://127.0.0.1:1/?key=SECRET")
            .send()
            .unwrap_err();
        assert!(error.to_string().contains("SECRET"));
        let error = unreachable(error);
        assert!(!format!("{error} {error:?}").contains("SECRET"));
    }
}
