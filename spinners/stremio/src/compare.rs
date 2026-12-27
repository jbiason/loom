//! Finding what was watched between two checks, by how Stremio's counters
//! changed. Nothing here uses the network or the disk.
//!
//! What was played and what was marked as watched by hand are found apart.
//! Stremio doesn't say which is which, but marking changes fewer of the counters
//! than playing.

use std::collections::BTreeSet;

use crate::{
    cinemeta::Episode,
    stremio::Playback,
    watched::{self, episodes},
};

/// Whether a movie was watched, for the first time or again. `again_at` is
/// what `again_at` gave when it was found the last time.
pub fn movie(before: &Playback, again_at: Option<u64>, now: &Playback) -> bool {
    // Once it's 1, it stays, so it only tells the first time.
    let first = before.flagged_watched == 0;
    let again = again_at.is_some_and(|total| now.overall_time_watched > total);
    now.flagged_watched == 1 && (first || again)
}

/// Whether a movie that `movie` found had been watched before, or marked so by
/// hand.
pub fn movie_again(before: &Playback) -> bool {
    before.flagged_watched == 1 || before.times_watched > 0
}

/// Whether a movie was marked as watched by hand, without having been played.
pub fn movie_marked(before: &Playback, now: &Playback) -> bool {
    now.flagged_watched == 0 && before.times_watched == 0 && now.times_watched > 0
}

/// How much of a movie has to be played, ever, to count as watched again: what
/// was left of this time, and then the 70% that Stremio asks for. `None` if
/// it wasn't watched yet.
pub fn again_at(now: &Playback) -> Option<u64> {
    if now.flagged_watched == 0 || now.duration == 0 {
        return None;
    }
    // It goes back to the start after the end.
    let left = match now.time_offset {
        0 => 0,
        offset => now.duration.saturating_sub(offset),
    };
    Some(now.overall_time_watched + left + now.duration / 10 * 7)
}

/// How many episodes of a series were played.
pub fn played(before: &Playback, now: &Playback) -> usize {
    // Marking the whole series by hand counts as one, but takes no time.
    if now.overall_time_watched <= before.overall_time_watched {
        return 0;
    }
    let played = now.times_watched.saturating_sub(before.times_watched);
    usize::try_from(played).unwrap_or(usize::MAX)
}

/// The ids of the episodes of a series that were watched, for the first time
/// or again, in the order of `list` (all of the series' episodes, or none if
/// they aren't known). There may be fewer than `played`, when it can't be told
/// which ones they were.
pub fn series(before: &Playback, now: &Playback, list: &[Episode]) -> Vec<String> {
    let played = played(before, now);
    if played == 0 {
        return Vec::new();
    }
    let (Some(old), Some(all)) = (marked(before, list), marked(now, list)) else {
        return without_list(before, now).into_iter().collect();
    };

    // Marking an episode by hand marks it here too, but isn't counted as
    // played. If there are too many, the ones right before the current episode
    // are the likely ones.
    let mut found: Vec<usize> = all.difference(&old).copied().collect();
    if found.len() > played {
        let current = place(now, list).unwrap_or(list.len());
        found.sort_by_key(|&index| (index > current, index.abs_diff(current)));
        found.truncate(played);
    }

    // The others were marked already, so they were watched again.
    let count = played - found.len();
    if count > 0 {
        let watched_before = |index: &usize| old.contains(index) && !found.contains(index);
        found.extend(again(before, now, list, count, watched_before));
    }
    found.sort_unstable();
    found
        .into_iter()
        .map(|index| list[index].id.clone())
        .collect()
}

/// Whether an episode that `series` found had been watched before, or marked so
/// by hand.
pub fn series_again(before: &Playback, now: &Playback, list: &[Episode], video: &str) -> bool {
    match (marked(before, list), marked(now, list)) {
        (Some(old), Some(_)) => old.iter().any(|&index| list[index].id == video),
        // Without the list, only that no episode was marked since: it was then
        // one that already was.
        _ => now.watched.is_some() && now.watched == before.watched,
    }
}

/// The ids of the episodes of a series that were marked as watched by hand, in
/// the order of `list`: the ones newly marked that aren't in `played`, which is
/// what `series` found. None if the list isn't known.
///
/// Marking the whole series at once doesn't mark its episodes, so it finds none.
pub fn series_marked(
    before: &Playback,
    now: &Playback,
    list: &[Episode],
    played: &[String],
) -> Vec<String> {
    let (Some(old), Some(all)) = (marked(before, list), marked(now, list)) else {
        return Vec::new();
    };
    all.difference(&old)
        .map(|&index| list[index].id.clone())
        .filter(|id| !played.contains(id))
        .collect()
}

/// The places in `list` of the `count` episodes that were watched again, or of
/// only one of them if the others can't be told. They have to be some that
/// were watched before.
fn again(
    before: &Playback,
    now: &Playback,
    list: &[Episode],
    count: usize,
    watched_before: impl Fn(&usize) -> bool,
) -> Vec<usize> {
    let Some(current) = place(now, list) else {
        return Vec::new();
    };
    // The last one watched is the current one, or the one before: Stremio
    // moves to the next when one ends.
    let last = if now.flagged_watched == 1 {
        Some(current)
    } else {
        current.checked_sub(1)
    };
    let earlier = place(before, list);

    // The ones since the last check, if they are exactly as many. If the
    // current one was watched by then, it was counted by then too.
    if let (Some(earlier), Some(last)) = (earlier, last) {
        let first = earlier + usize::from(before.flagged_watched == 1);
        let between: Vec<usize> = (first..=last).filter(&watched_before).collect();
        if between.len() == count {
            return between;
        }
    }

    // Otherwise, the user went to another part of the series.
    let just_moved = now.time_watched == 0 && now.time_offset <= 1;
    let left_open = earlier.filter(|_| before.time_watched > 0 && before.flagged_watched == 0);
    let one = if now.flagged_watched == 1 || just_moved {
        last
    } else {
        left_open.or(last)
    };
    one.filter(watched_before).into_iter().collect()
}

/// The last episode watched of a series whose list isn't known, as far as it
/// can be told.
fn without_list(before: &Playback, now: &Playback) -> Option<String> {
    if now.flagged_watched == 1 {
        return now.video_id.clone();
    }
    let last = |playback: &Playback| {
        let last = watched::last(playback.watched.as_deref()?)?;
        Some(last.to_owned())
    };
    let left_open = || {
        before
            .video_id
            .clone()
            .filter(|_| before.time_watched > 0 && before.flagged_watched == 0)
    };
    last(now)
        .filter(|id| last(before).as_ref() != Some(id))
        .or_else(left_open)
}

/// The places in `list` of the episodes marked as watched, or `None` if they
/// can't be told.
fn marked(playback: &Playback, list: &[Episode]) -> Option<BTreeSet<usize>> {
    if list.is_empty() {
        return None;
    }
    let Some(watched) = &playback.watched else {
        return Some(BTreeSet::new());
    };
    episodes(watched, list)
        .inspect_err(|error| tracing::debug!(watched, %error, "Can't tell the watched episodes"))
        .ok()
}

/// The place in `list` of the current episode.
fn place(playback: &Playback, list: &[Episode]) -> Option<usize> {
    let id = playback.video_id.as_ref()?;
    list.iter().position(|episode| episode.id == *id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watched::tests::write;

    /// The length of everything here.
    const DURATION: u64 = 1000;

    /// Three seasons of five episodes.
    fn list() -> Vec<Episode> {
        (1..=3)
            .flat_map(|season| {
                (1..=5).map(move |number| Episode {
                    id: format!("tt1:{season}:{number}"),
                    name: None,
                    season: Some(season),
                    episode: Some(number),
                    description: None,
                })
            })
            .collect()
    }

    /// Someone using Stremio, which changes the counters as its player does.
    #[derive(Clone)]
    struct User(Playback);

    impl User {
        /// Someone who watched these, and stopped at `current`.
        fn watched(marked: &[&str], current: &str) -> Self {
            Self(Playback {
                times_watched: marked.len() as u64,
                overall_time_watched: 100_000,
                time_offset: 1,
                duration: DURATION,
                video_id: Some(current.to_owned()),
                watched: Some(write(marked, &list())),
                ..Playback::default()
            })
        }

        /// Plays from where it is up to `time`.
        fn play(mut self, id: &str, time: u64) -> Self {
            let playback = &mut self.0;
            if playback.video_id.as_deref() != Some(id) {
                playback.video_id = Some(id.to_owned());
                playback.time_watched = 0;
                playback.flagged_watched = 0;
                playback.time_offset = 0;
            }
            let time_played = time - playback.time_offset;
            playback.time_watched += time_played;
            playback.overall_time_watched += time_played;
            playback.time_offset = time;
            if playback.flagged_watched == 0 && playback.time_watched > DURATION / 10 * 7 {
                playback.flagged_watched = 1;
                playback.times_watched += 1;
                self.mark(&[id])
            } else {
                self
            }
        }

        /// Plays all of it, so Stremio moves to the next.
        fn finish(self, id: &str) -> Self {
            let mut user = self.play(id, DURATION);
            let list = list();
            let index = list.iter().position(|episode| episode.id == id).unwrap();
            if let Some(next) = list.get(index + 1) {
                user.0.video_id = Some(next.id.clone());
                user.0.time_watched = 0;
                user.0.flagged_watched = 0;
                user.0.time_offset = 1;
            }
            user
        }

        /// Marks episodes by hand.
        fn mark(mut self, ids: &[&str]) -> Self {
            let list = list();
            let watched = self.0.watched.as_deref().unwrap();
            let mut marked: Vec<&str> = episodes(watched, &list)
                .unwrap()
                .into_iter()
                .map(|index| list[index].id.as_str())
                .collect();
            marked.extend(ids);
            self.0.watched = Some(write(&marked, &list));
            self
        }

        /// What is found, coming from `before`.
        fn since(&self, before: &Self) -> Vec<String> {
            series(&before.0, &self.0, &list())
        }
    }

    #[test]
    fn finds_new_episodes() {
        let before = User::watched(&["tt1:1:1"], "tt1:1:2");
        let one = before.clone().finish("tt1:1:2");
        assert_eq!(one.since(&before), ["tt1:1:2"]);
        assert_eq!(one.since(&one), [""; 0]);

        let still_open = before.clone().play("tt1:1:2", 800);
        assert_eq!(still_open.since(&before), ["tt1:1:2"]);
        assert_eq!(
            still_open.clone().finish("tt1:1:2").since(&still_open),
            [""; 0]
        );

        let two = one.finish("tt1:1:3");
        assert_eq!(two.since(&before), ["tt1:1:2", "tt1:1:3"]);
    }

    #[test]
    fn finds_all_of_a_series_never_seen() {
        let marked = ["tt1:1:1", "tt1:1:2", "tt1:2:4"];
        let nothing = User(Playback::default());
        let watched = User::watched(&marked, "tt1:2:5");
        assert_eq!(watched.since(&nothing), marked);
        // One of them twice, and Stremio doesn't tell which.
        let twice = watched.finish("tt1:1:1");
        assert_eq!(twice.since(&nothing), marked);
    }

    #[test]
    fn leaves_out_what_was_not_watched() {
        let before = User::watched(&["tt1:1:1"], "tt1:1:2");
        let opened = before.clone().play("tt1:1:2", 100);
        assert_eq!(opened.since(&before), [""; 0]);
        let marked = before.clone().mark(&["tt1:1:2", "tt1:1:3"]);
        assert_eq!(marked.since(&before), [""; 0]);
        let mut whole_series = before.clone();
        whole_series.0.times_watched += 1;
        assert_eq!(whole_series.since(&before), [""; 0]);
    }

    #[test]
    fn tells_played_from_marked_by_hand() {
        let before = User::watched(&[], "tt1:1:1");
        let marked = before.clone().mark(&["tt1:1:1", "tt1:1:2", "tt1:1:3"]);
        assert_eq!(marked.finish("tt1:1:4").since(&before), ["tt1:1:4"]);
        let marked = before.clone().finish("tt1:1:2").mark(&["tt1:3:1"]);
        assert_eq!(marked.since(&before), ["tt1:1:2"]);
    }

    #[test]
    fn finds_episodes_marked_by_hand() {
        let before = User::watched(&["tt1:1:1"], "tt1:1:2");
        let marked = |after: &User| {
            let played = after.since(&before);
            series_marked(&before.0, &after.0, &list(), &played)
        };
        assert_eq!(marked(&before), [""; 0]);
        let season = before.clone().mark(&["tt1:2:1", "tt1:2:2"]);
        assert_eq!(marked(&season), ["tt1:2:1", "tt1:2:2"]);
        // The one that was played isn't among them.
        assert_eq!(marked(&before.clone().finish("tt1:1:2")), [""; 0]);
        let both = before.clone().finish("tt1:1:2").mark(&["tt1:3:1"]);
        assert_eq!(marked(&both), ["tt1:3:1"]);
        assert_eq!(series_marked(&before.0, &season.0, &[], &[]), [""; 0]);
    }

    #[test]
    fn finds_an_episode_watched_again() {
        let all = ["tt1:1:1", "tt1:1:2", "tt1:1:3", "tt1:1:4", "tt1:1:5"];
        let before = User::watched(&all, "tt1:2:1");

        let still_open = before.clone().play("tt1:1:2", 800);
        assert_eq!(still_open.since(&before), ["tt1:1:2"]);
        assert_eq!(
            still_open.clone().finish("tt1:1:2").since(&still_open),
            [""; 0]
        );
        assert_eq!(before.clone().finish("tt1:1:2").since(&before), ["tt1:1:2"]);

        // One after another, with a check in the middle of the second.
        let middle = still_open.finish("tt1:1:2").play("tt1:1:3", 300);
        assert_eq!(middle.clone().finish("tt1:1:3").since(&middle), ["tt1:1:3"]);
        let next = middle.clone().finish("tt1:1:3").play("tt1:1:4", 200);
        assert_eq!(next.since(&middle), ["tt1:1:3"]);
    }

    #[test]
    fn tells_new_episodes_from_watched_again() {
        let before = User::watched(&["tt1:1:1", "tt1:1:2"], "tt1:1:2");
        let after = before.clone().finish("tt1:1:2").finish("tt1:1:3");
        assert_eq!(after.since(&before), ["tt1:1:2", "tt1:1:3"]);
        let again =
            |after: &User, list: &[Episode], video| series_again(&before.0, &after.0, list, video);
        assert!(again(&after, &list(), "tt1:1:2"));
        assert!(!again(&after, &list(), "tt1:1:3"));

        // Without the list.
        assert!(again(&before.clone().finish("tt1:1:2"), &[], "tt1:1:2"));
        assert!(!again(&before.clone().finish("tt1:1:3"), &[], "tt1:1:3"));
    }

    #[test]
    fn finds_an_episode_left_for_another_part() {
        let marked = ["tt1:1:1", "tt1:1:2", "tt1:1:3", "tt1:1:4", "tt1:1:5"];
        let before = User::watched(&marked, "tt1:2:1").play("tt1:1:2", 300);
        let after = before.clone().play("tt1:1:2", 800).play("tt1:3:1", 100);
        assert_eq!(after.since(&before), ["tt1:1:2"]);
    }

    #[test]
    fn does_not_count_an_episode_twice() {
        // At the check, it was watched and counted, but still open.
        let marked = ["tt1:1:1", "tt1:1:2", "tt1:1:3"];
        let before = User::watched(&marked, "tt1:1:4").play("tt1:1:2", 800);
        let after = before.clone().finish("tt1:1:2").finish("tt1:1:3");
        assert_eq!(after.since(&before), ["tt1:1:3"]);
    }

    #[test]
    fn finds_several_watched_again() {
        let marked = ["tt1:1:1", "tt1:1:2", "tt1:1:3"];
        let before = User::watched(&marked, "tt1:1:4").play("tt1:1:1", 300);
        let after = before.clone().finish("tt1:1:1").finish("tt1:1:2");
        assert_eq!(after.since(&before), ["tt1:1:1", "tt1:1:2"]);
        let and_new = after.finish("tt1:1:3").finish("tt1:1:4");
        assert_eq!(
            and_new.since(&before),
            ["tt1:1:1", "tt1:1:2", "tt1:1:3", "tt1:1:4"]
        );
        // Without having seen the first one start, only the last is certain.
        let before = User::watched(&marked, "tt1:1:4");
        let after = before.clone().finish("tt1:1:1").finish("tt1:1:2");
        assert_eq!(after.since(&before), ["tt1:1:2"]);
    }

    #[test]
    fn finds_nothing_when_it_can_not_tell() {
        // Watched again, but then went to an episode after one never watched.
        let marked = ["tt1:1:1", "tt1:1:2"];
        let before = User::watched(&marked, "tt1:1:3");
        let after = before.clone().finish("tt1:1:1").play("tt1:3:1", 100);
        assert_eq!(after.since(&before), [""; 0]);
    }

    #[test]
    fn does_without_the_list() {
        let before = User::watched(&["tt1:1:1"], "tt1:1:2");
        let since = |after: &User| series(&before.0, &after.0, &[]);
        assert_eq!(since(&before.clone().play("tt1:1:2", 800)), ["tt1:1:2"]);
        assert_eq!(since(&before.clone().finish("tt1:1:2")), ["tt1:1:2"]);
        assert_eq!(since(&before.clone().finish("tt1:1:1")), [""; 0]);
    }

    #[test]
    fn finds_movies() {
        let new = Playback {
            duration: DURATION,
            ..Playback::default()
        };
        // Marking it by hand.
        let marked = Playback {
            times_watched: 1,
            ..new.clone()
        };
        assert!(!movie(&new, None, &marked));
        assert!(movie_marked(&new, &marked));
        assert!(!movie_marked(&marked, &marked));
        assert!(!movie_marked(&marked, &new));

        // At 75%, and then with the rest of it.
        let first = Playback {
            times_watched: 2,
            flagged_watched: 1,
            overall_time_watched: 750,
            time_offset: 750,
            ..marked.clone()
        };
        assert!(movie(&marked, None, &first));
        assert!(!movie_again(&new));
        assert!(movie_again(&marked));
        assert!(movie_again(&first));
        assert!(!movie_marked(&marked, &first));
        assert!(!movie_marked(&new, &first));
        let total = again_at(&first);
        assert_eq!(total, Some(1700));
        let ended = Playback {
            overall_time_watched: 1000,
            time_offset: 0,
            ..first.clone()
        };
        assert!(!movie(&first, total, &ended));
        assert_eq!(again_at(&ended), total);

        // Again: a part of it, and then most of it.
        let mut again = Playback {
            overall_time_watched: 1300,
            time_offset: 300,
            ..ended.clone()
        };
        assert!(!movie(&ended, total, &again));
        again.overall_time_watched = 1701;
        assert!(movie(&ended, total, &again));
    }
}
