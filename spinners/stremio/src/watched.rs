//! Finding which episodes of a series were watched. Nothing here uses the
//! network or the disk.
//!
//! Stremio keeps them in a text such as
//! `tt0903747:2:2:14:eJyTZwAAAEAAIA==`, with three parts:
//!
//! - the id of the last episode watched, in the order of the series, which
//!   may have `:` too;
//! - its place in the list of episodes, from 1;
//! - a bit for each episode, 1 if it was watched, in Base64 and compressed.
//!
//! The list isn't there, so the bits only make sense with one in the same
//! order. Since episodes may be added to it, the first two parts tell how much
//! it moved.

use std::io::{self, Read};

use base64::{Engine, prelude::BASE64_STANDARD};
use flate2::read::ZlibDecoder;

use crate::cinemeta::Episode;

/// Why the watched episodes can't be told.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("it doesn't have three parts")]
    Parts,
    #[error("its bits can't be read: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("its bits can't be read: {0}")]
    Zlib(#[from] io::Error),
    /// The bits are for another list than the one given.
    #[error("the last episode watched, {0:?}, isn't in the list")]
    UnknownEpisode(String),
}

/// The episodes of `list` that `watched` has as watched. The list has to be in
/// order.
pub fn episodes<'a>(watched: &str, list: &'a [Episode]) -> Result<Vec<&'a Episode>, Error> {
    let mut parts = watched.rsplitn(3, ':');
    let (Some(bits), Some(Ok(place)), Some(last)) = (
        parts.next(),
        parts.next().map(str::parse::<usize>),
        parts.next(),
    ) else {
        return Err(Error::Parts);
    };
    let bits = read_bits(bits)?;

    let now = list
        .iter()
        .position(|episode| episode.id == last)
        .ok_or_else(|| Error::UnknownEpisode(last.to_owned()))?;
    // An episode's place when the text was written, given the one it has now.
    let before = |index: usize| (index + place).checked_sub(now + 1);
    Ok(list
        .iter()
        .enumerate()
        .filter(|(index, _)| before(*index).is_some_and(|index| is_set(&bits, index)))
        .map(|(_, episode)| episode)
        .collect())
}

fn read_bits(text: &str) -> Result<Vec<u8>, Error> {
    let compressed = BASE64_STANDARD.decode(text)?;
    let mut bits = Vec::new();
    ZlibDecoder::new(compressed.as_slice()).read_to_end(&mut bits)?;
    Ok(bits)
}

/// Whether the bit at `index` is 1. The ones past the end are 0.
fn is_set(bits: &[u8], index: usize) -> bool {
    bits.get(index / 8)
        .is_some_and(|byte| byte >> (index % 8) & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From a real account: the episodes 2 to 4 of the season 4, with 43
    /// before that season.
    const REAL: &str = "tt10986410:4:4:47:eJxjYACCAgYAAOcAcQ==";

    fn episode(season: u32, number: u32) -> Episode {
        Episode {
            id: format!("tt10986410:{season}:{number}"),
            name: None,
            season: Some(season),
            episode: Some(number),
            description: None,
        }
    }

    /// The series' episodes, with this many specials first.
    fn list(specials: u32) -> Vec<Episode> {
        [(0, specials), (1, 10), (2, 12), (3, 12), (4, 10)]
            .into_iter()
            .flat_map(|(season, count)| (1..=count).map(move |number| episode(season, number)))
            .collect()
    }

    fn ids(watched: &str, list: &[Episode]) -> Vec<String> {
        episodes(watched, list)
            .unwrap()
            .into_iter()
            .map(|episode| episode.id.clone())
            .collect()
    }

    #[test]
    fn reads_the_watched_ones() {
        let watched = ["tt10986410:4:2", "tt10986410:4:3", "tt10986410:4:4"];
        assert_eq!(ids(REAL, &list(9)), watched);
    }

    #[test]
    fn follows_a_list_that_moved() {
        let watched = ["tt10986410:4:2", "tt10986410:4:3", "tt10986410:4:4"];
        assert_eq!(ids(REAL, &list(11)), watched);
        assert_eq!(ids(REAL, &list(0)), watched);
    }

    #[test]
    fn refuses_what_it_can_not_read() {
        let list = list(9);
        assert!(matches!(episodes("", &list), Err(Error::Parts)));
        assert!(matches!(episodes("tt1:x:eJw=", &list), Err(Error::Parts)));
        assert!(matches!(
            episodes("tt1:1:???", &list),
            Err(Error::Base64(_))
        ));
        assert!(matches!(episodes("tt1:1:AAAA", &list), Err(Error::Zlib(_))));
        // What movies have.
        assert!(matches!(
            episodes("undefined:1:eJwDAAAAAAE=", &list),
            Err(Error::UnknownEpisode(id)) if id == "undefined"
        ));
    }
}
