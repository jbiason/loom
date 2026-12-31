//! What Loom shows for a movie or an episode. Nothing here uses the network or
//! the disk.

use chrono::SecondsFormat;
use loom_client::markdown;

use crate::{
    cinemeta::{Episode, Info, is_imdb},
    state::Watch,
    stremio::Kind,
    youtube,
};

/// The id of the entry in Loom. It has the date, since what's watched again
/// has another entry.
pub fn id(watch: &Watch) -> String {
    let at = watch.at.to_rfc3339_opts(SecondsFormat::Secs, true);
    format!("{}@{at}", watch.video)
}

/// The page on IMDb (for an episode, the one of its series), or on YouTube for
/// its videos.
pub fn link(watch: &Watch) -> Option<String> {
    if is_imdb(&watch.title) {
        Some(format!("https://www.imdb.com/title/{}/", watch.title))
    } else {
        youtube::link(&watch.title)
    }
}

/// The title in bold, the summary, and which time it was if it was watched
/// before, in Markdown, with what `info` has. A video from YouTube has its
/// `channel` before the title. `None` if there's no title.
pub fn text(watch: &Watch, info: Option<&Info>, channel: Option<&str>) -> Option<String> {
    let name = info
        .and_then(|info| filled(Some(&info.name)))
        .or_else(|| filled(Some(&watch.name)))?;
    let (title, summary) = match watch.kind {
        Kind::Series => {
            let episode =
                info.and_then(|info| info.videos.iter().find(|video| video.id == watch.video));
            let title = match episode_title(watch, episode) {
                Some(episode) => format!("{name}: {episode}"),
                None => name.to_owned(),
            };
            (title, episode.and_then(|one| one.description.as_ref()))
        }
        Kind::Movie | Kind::Other => {
            let title = match info.and_then(|info| filled(info.year.as_ref())) {
                Some(year) => format!("{name} ({year})"),
                None => name.to_owned(),
            };
            (title, info.and_then(|info| info.description.as_ref()))
        }
    };

    let title = match channel.map(str::trim).filter(|channel| !channel.is_empty()) {
        Some(channel) => format!("{channel}: {title}"),
        None => title,
    };
    let title = markdown::escape(markdown::collapse(&title).trim(), Some('*'));
    let mut text = format!("**{title}**");
    if let Some(summary) = filled(summary) {
        text.push_str("\n\n> ");
        text.push_str(&markdown::line(summary));
    }
    if watch.times > 1 {
        let times = ordinal(watch.times);
        text.push_str(&format!("\n\n(Watched for the {times} time)"));
    }
    Some(text)
}

/// A number such as "2nd".
fn ordinal(number: u32) -> String {
    let suffix = match (number % 10, number % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{number}{suffix}")
}

/// An episode's number and name, such as "S02E02 Grilled", or what is known of
/// them.
fn episode_title(watch: &Watch, episode: Option<&Episode>) -> Option<String> {
    let number = match episode.and_then(|episode| episode.season.zip(episode.episode)) {
        Some((season, number)) => Some(format!("S{season:02}E{number:02}")),
        None => number(watch),
    };
    let name = episode.and_then(|episode| filled(episode.name.as_ref()));
    match (number, name) {
        (Some(number), Some(name)) => Some(format!("{number} {name}")),
        (number, name) => number.or(name.map(str::to_owned)),
    }
}

/// An episode's number, from its id. It's usually the one of the series, the
/// season and the number ("tt0903747:2:2"), or without the season.
fn number(watch: &Watch) -> Option<String> {
    let rest = watch.video.strip_prefix(&watch.title)?.strip_prefix(':')?;
    let parts: Result<Vec<u32>, _> = rest.split(':').map(str::parse).collect();
    match parts.ok()?.as_slice() {
        [season, number] => Some(format!("S{season:02}E{number:02}")),
        [number] => Some(format!("E{number:02}")),
        _ => None,
    }
}

/// A text that isn't blank.
fn filled(text: Option<&String>) -> Option<&str> {
    text.map(|text| text.trim()).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something watched, always at the same time.
    fn watch(kind: Kind, name: &str, title: &str, video: &str) -> Watch {
        Watch {
            kind,
            title: title.to_owned(),
            name: name.to_owned(),
            video: video.to_owned(),
            at: "2026-12-27T21:40:05.135Z".parse().unwrap(),
            times: 1,
        }
    }

    /// What's known of a title, with a single episode.
    fn info(name: &str, year: Option<&str>, description: &str) -> Info {
        Info {
            name: name.to_owned(),
            year: year.map(str::to_owned),
            description: Some(description.to_owned()),
            videos: vec![Episode {
                id: "tt0903747:2:2".to_owned(),
                name: Some("Grilled".to_owned()),
                season: Some(2),
                episode: Some(2),
                description: Some("Walt and Jesse\nfind themselves...".to_owned()),
            }],
        }
    }

    #[test]
    fn writes_a_movie() {
        let watch = watch(Kind::Movie, "Dune", "tt1160419", "tt1160419");
        let info = info("Dune", Some("2021"), "Paul Atreides arrives...");
        assert_eq!(
            text(&watch, Some(&info), None).unwrap(),
            "**Dune (2021)**\n\n> Paul Atreides arrives..."
        );
        assert_eq!(id(&watch), "tt1160419@2026-12-27T21:40:05Z");
        assert_eq!(
            link(&watch).unwrap(),
            "https://www.imdb.com/title/tt1160419/"
        );
    }

    #[test]
    fn writes_an_episode() {
        let info = info("Breaking Bad", Some("2008–2013"), "A chemistry teacher...");
        let grilled = watch(Kind::Series, "Breaking Bad", "tt0903747", "tt0903747:2:2");
        assert_eq!(
            text(&grilled, Some(&info), None).unwrap(),
            "**Breaking Bad: S02E02 Grilled**\n\n> Walt and Jesse find themselves..."
        );
        assert_eq!(
            link(&grilled).unwrap(),
            "https://www.imdb.com/title/tt0903747/"
        );
        // The summary of the series isn't the episode's.
        let unknown = watch(Kind::Series, "Breaking Bad", "tt0903747", "tt0903747:0:12");
        assert_eq!(
            text(&unknown, Some(&info), None).unwrap(),
            "**Breaking Bad: S00E12**"
        );
    }

    #[test]
    fn tells_which_time_it_was() {
        let mut watch = watch(Kind::Movie, "Dune", "tt1160419", "tt1160419");
        watch.times = 2;
        let info = info("Dune", Some("2021"), "Paul Atreides arrives...");
        assert_eq!(
            text(&watch, Some(&info), None).unwrap(),
            "**Dune (2021)**\n\n> Paul Atreides arrives...\n\n(Watched for the 2nd time)"
        );
        assert_eq!(
            text(&watch, None, None).unwrap(),
            "**Dune**\n\n(Watched for the 2nd time)"
        );
        let ordinals = [3, 4, 11, 12, 13, 21, 22, 111].map(ordinal);
        assert_eq!(
            ordinals,
            [
                "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "111th"
            ]
        );
    }

    #[test]
    fn leaves_out_what_is_missing() {
        let text = |kind, name, video| text(&watch(kind, name, "x:1", video), None, None);
        assert_eq!(text(Kind::Movie, "Dune", "x:1").unwrap(), "**Dune**");
        assert_eq!(text(Kind::Movie, " ", "x:1"), None);
        assert_eq!(
            text(Kind::Series, "Some Series", "x:1:3:14").unwrap(),
            "**Some Series: S03E14**"
        );
        assert_eq!(
            text(Kind::Series, "Some Series", "x:1:5").unwrap(),
            "**Some Series: E05**"
        );
        assert_eq!(
            text(Kind::Series, "Some Series", "x:1:finale").unwrap(),
            "**Some Series**"
        );
        assert_eq!(link(&watch(Kind::Movie, "Dune", "x:1", "x:1")), None);
    }

    #[test]
    fn writes_a_video_from_youtube() {
        let id = "yt_id:dQw4w9WgXcQ";
        let mut watch = watch(Kind::Movie, "Never Gonna Give You Up", id, id);
        assert_eq!(
            text(&watch, None, Some("Rick Astley")).unwrap(),
            "**Rick Astley: Never Gonna Give You Up**"
        );
        assert_eq!(
            link(&watch).unwrap(),
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        );
        // When YouTube doesn't tell the channel.
        for channel in [None, Some(" ")] {
            assert_eq!(
                text(&watch, None, channel).unwrap(),
                "**Never Gonna Give You Up**"
            );
        }
        watch.times = 2;
        assert_eq!(
            text(&watch, None, Some("Rick Astley")).unwrap(),
            "**Rick Astley: Never Gonna Give You Up**\n\n(Watched for the 2nd time)"
        );
    }

    #[test]
    fn escapes_names() {
        let watch = watch(Kind::Movie, "*batteries not_ [included]", "x:1", "x:1");
        assert_eq!(
            text(&watch, None, None).unwrap(),
            r"**\*batteries not\_ \[included\]**"
        );
    }
}
