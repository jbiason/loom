//! Finding what was watched, and keeping the state up to date.

use chrono::Utc;

use crate::{
    cinemeta::{self, Cinemeta},
    compare,
    state::{State, Watch},
    stremio::{Kind, Playback, Title},
};

/// What was watched of `title` since it was noted in `state`, which isn't
/// changed. Fails if Cinemeta can't be asked for the episodes of a series.
pub fn find(
    title: &Title,
    state: &State,
    cinemeta: &Cinemeta,
) -> Result<Vec<Watch>, cinemeta::Error> {
    let now = &title.state;
    tracing::debug!(id = title.id, name = title.name, ?now, "A title changed");
    let seen = state.titles.get(&title.id);
    // One that Stremio didn't have at the last check may still be old, such
    // as from another account.
    if seen.is_none() && now.last_watched <= state.start {
        return Ok(Vec::new());
    }
    let nothing = Playback::default();
    let before = seen.map_or(&nothing, |seen| &seen.playback);

    let videos = match title.kind {
        Kind::Movie => {
            let again_at = seen.and_then(|seen| seen.again_at);
            if compare::movie(before, again_at, now) {
                vec![title.id.clone()]
            } else {
                Vec::new()
            }
        }
        Kind::Series => {
            let played = compare::played(before, now);
            if played == 0 {
                return Ok(Vec::new());
            }
            let list = cinemeta
                .info(title.kind, &title.id)?
                .map(|info| info.videos)
                .unwrap_or_default();
            let videos = compare::series(before, now, &list);
            if videos.len() < played {
                tracing::warn!(
                    id = title.id,
                    name = title.name,
                    played,
                    found = videos.len(),
                    "Can't tell all the episodes that were watched"
                );
            }
            videos
        }
        Kind::Other => Vec::new(),
    };

    let at = now.last_watched.unwrap_or_else(Utc::now);
    Ok(videos
        .into_iter()
        .map(|video| Watch {
            kind: title.kind,
            title: title.id.clone(),
            name: title.name.clone(),
            video,
            at,
        })
        .collect())
}
