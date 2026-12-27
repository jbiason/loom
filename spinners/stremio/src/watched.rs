//! Reading which episodes of a series were watched. Nothing here uses the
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

use std::{
    collections::BTreeSet,
    io::{self, Read},
};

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

/// The places in `list` of the episodes that `watched` has as watched. The
/// list has to be in order.
pub fn episodes(watched: &str, list: &[Episode]) -> Result<BTreeSet<usize>, Error> {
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
    Ok((0..list.len())
        .filter(|index| before(*index).is_some_and(|index| is_set(&bits, index)))
        .collect())
}

/// The id of the last episode watched, in the order of the series.
pub fn last(watched: &str) -> Option<&str> {
    // Stremio writes this when it doesn't know the episodes either.
    watched
        .rsplitn(3, ':')
        .nth(2)
        .filter(|id| *id != "undefined")
}

/// Reads the bits, one for each episode, which are compressed and in Base64.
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
pub mod tests {
    use std::io::Write;

    use flate2::{Compression, write::ZlibEncoder};

    use super::*;

    /// Writes the episodes of `list` with these ids as Stremio does.
    pub fn write(ids: &[&str], list: &[Episode]) -> String {
        let mut bits = vec![0; list.len().div_ceil(8)];
        let mut last = 0;
        for (index, episode) in list.iter().enumerate() {
            if ids.contains(&episode.id.as_str()) {
                bits[index / 8] |= 1 << (index % 8);
                last = index;
            }
        }
        let mut compressed = ZlibEncoder::new(Vec::new(), Compression::default());
        compressed.write_all(&bits).unwrap();
        let bits = BASE64_STANDARD.encode(compressed.finish().unwrap());
        format!("{}:{}:{bits}", list[last].id, last + 1)
    }

    /// From a real account: the episodes 2 to 4 of the season 4, with 43
    /// before that season.
    const REAL: &str = "tt10986410:4:4:47:eJxjYACCAgYAAOcAcQ==";

    /// An episode of the series.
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

    /// The ids of the episodes in `list` that `watched` has as watched.
    fn ids(watched: &str, list: &[Episode]) -> Vec<String> {
        episodes(watched, list)
            .unwrap()
            .into_iter()
            .map(|index| list[index].id.clone())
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
    fn reads_the_last_one() {
        assert_eq!(last(REAL), Some("tt10986410:4:4"));
        assert_eq!(last("undefined:1:eJwDAAAAAAE="), None);
        assert_eq!(last(""), None);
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
