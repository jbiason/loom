//! Sending posts to Loom, keeping track of how far it got.

use std::io;

use loom_client::Loom;

use crate::{
    config::Config,
    media::{self, Downloader, Media},
    post::Post,
    server::{self, Account, Server},
    state::State,
};

/// Why sending stopped. What was sent until then is in the state, so the
/// next run goes on from there.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Loom(#[from] loom_client::Error),
    #[error(transparent)]
    Server(#[from] server::Error),
    #[error("failed to save the state: {0}")]
    State(#[from] io::Error),
}

/// Both sides, for sending posts from one to the other.
pub struct Sync<'a> {
    /// The account's name in the command line.
    pub name: &'a str,
    pub config: &'a Config,
    pub loom: &'a Loom,

    /// What Loom knows the account's entries by.
    pub source: &'a str,
    pub server: &'a Server,
    pub downloader: &'a Downloader,
    pub account: &'a Account,

    /// The account's newest posts, to look for edits in.
    pub recent: &'a [Post],
}

/// How many posts were sent, or not.
#[derive(Debug, Default)]
pub struct Counts {
    pub created: usize,
    pub replaced: usize,

    /// Left out: boosts, direct messages, replies to others.
    pub skipped: usize,

    /// Kept to try again.
    pub failed: usize,
}

impl Counts {
    /// The knots sent to Loom: the new ones, and the ones sent again.
    pub fn knots(&self) -> usize {
        self.created + self.replaced
    }
}

/// What happened to a post.
enum Sent {
    Created,
    Replaced,
    Skipped,

    /// Loom refused it, or a file of it can't be downloaded for now.
    Failed,
}

/// What happened to a post's file.
enum CopiedFile {
    /// It's in Loom, with this attachment id.
    Attached(i32),

    /// It can't be downloaded: the text links to it.
    Linked,

    /// Loom doesn't take it: the post goes without it.
    Skipped,

    /// It couldn't be downloaded for now.
    Failed,
}

impl Counts {
    /// Counts one more post, by what happened to it.
    fn add(&mut self, sent: &Sent) {
        *match sent {
            Sent::Created => &mut self.created,
            Sent::Replaced => &mut self.replaced,
            Sent::Skipped => &mut self.skipped,
            Sent::Failed => &mut self.failed,
        } += 1;
    }
}

impl Error {
    /// Whether it needs the user: trying again later wouldn't help.
    pub fn needs_user(&self) -> bool {
        match self {
            Self::Loom(error) => matches!(
                error,
                loom_client::Error::WrongToken | loom_client::Error::WrongAccount
            ),
            Self::Server(error) => matches!(error, server::Error::Unauthorized),
            Self::State(_) => true,
        }
    }
}

impl Sync<'_> {
    /// Sends the posts left from before. The ones that fail again stay for
    /// the next time; the ones gone from the server don't.
    pub fn send_pending(&self, state: &mut State, counts: &mut Counts) -> Result<(), Error> {
        for id in state.pending.clone() {
            match self.server.post(&id) {
                Ok(post) => {
                    self.handle(&post, state, counts)?;
                }
                Err(server::Error::Refused { status, .. }) if status.as_u16() == 404 => {
                    tracing::warn!(id, "The post is gone from the server; left out");
                    state.pending.retain(|pending| *pending != id);
                    counts.add(&Sent::Skipped);
                }
                Err(error @ server::Error::Refused { .. }) => {
                    tracing::warn!(id, %error, "Failed to get a post; trying again next time");
                    counts.add(&Sent::Failed);
                }
                Err(error) => return Err(error.into()),
            }
            state.save(self.name)?;
        }
        Ok(())
    }

    /// Sends the new posts, given from the oldest: whenever it stops, all
    /// the ones before the last handled were too.
    pub fn send_new(
        &self,
        posts: &[Post],
        state: &mut State,
        counts: &mut Counts,
    ) -> Result<(), Error> {
        for post in posts {
            let sent = self.handle(post, state, counts)?;
            state.last = Some(post.id.clone());
            // Going over a skipped post again is harmless, so it's not worth
            // a write.
            if !matches!(sent, Sent::Skipped) {
                state.save(self.name)?;
            }
        }
        if !posts.is_empty() {
            state.save(self.name)?;
        }
        Ok(())
    }

    /// Sends again the newest posts that were edited since they were handled.
    pub fn send_edited(&self, state: &mut State, counts: &mut Counts) -> Result<(), Error> {
        for post in self.recent.iter().rev() {
            let edited = state
                .edits
                .get(&post.id)
                .is_some_and(|known| *known != post.edited_at.as_deref().unwrap_or_default());
            // One waiting to be tried again gets its newest text then.
            if edited && !state.pending.contains(&post.id) {
                self.handle(post, state, counts)?;
                state.save(self.name)?;
            }
        }
        Ok(())
    }

    /// Sends a post, and notes in the state (without saving it) whether it
    /// has to be tried again, and which version of it was handled.
    fn handle(&self, post: &Post, state: &mut State, counts: &mut Counts) -> Result<Sent, Error> {
        let sent = self.send(post)?;
        state.pending.retain(|pending| *pending != post.id);
        if matches!(sent, Sent::Failed) {
            state.pending.push(post.id.clone());
        } else {
            let edited_at = post.edited_at.clone().unwrap_or_default();
            state.edits.insert(post.id.clone(), edited_at);
        }
        // Edits are only looked for in the newest posts.
        state
            .edits
            .retain(|id, _| self.recent.iter().any(|recent| recent.id == *id));
        counts.add(&sent);
        Ok(sent)
    }

    /// Sends a post, if it's one to bring. Loom refusing it isn't an error,
    /// since the others may work; Loom not working is.
    fn send(&self, post: &Post) -> Result<Sent, Error> {
        if !post.is_wanted(self.account, self.config.replies) {
            tracing::debug!(id = post.id, "Not a post to bring; left out");
            return Ok(Sent::Skipped);
        }
        tracing::info!(id = post.id, at = post.created_at, "Found a post");
        let mut attachments = Vec::new();
        let mut linked = Vec::new();
        for (number, media) in post.numbered_media() {
            let name = media.file_name(number);
            match self.copy_file(&post.id, media, &name)? {
                CopiedFile::Attached(id) => attachments.push(id),
                CopiedFile::Linked => linked.push(media),
                CopiedFile::Skipped => {}
                // Any file sent already is deleted by Loom after a day.
                CopiedFile::Failed => return Ok(Sent::Failed),
            }
        }
        let content = post.content(self.server.host(), &linked, self.config.descriptions);
        if content.is_empty() && attachments.is_empty() {
            tracing::warn!(id = post.id, "The post is empty; left out");
            return Ok(Sent::Skipped);
        }
        let entry = loom_client::Entry {
            occurred_at: &post.created_at,
            thread: &self.config.thread,
            content: &content,
            attachments: &attachments,
            location: None,
            source_url: post.url.as_deref(),
        };
        match self.loom.put(self.source, &post.id, &entry) {
            Ok(true) => {
                tracing::debug!(id = post.id, "Sent a post");
                Ok(Sent::Created)
            }
            Ok(false) => {
                tracing::debug!(id = post.id, "Sent a post again, replacing the one in Loom");
                Ok(Sent::Replaced)
            }
            Err(error @ loom_client::Error::Refused { status, .. })
                if !status.is_server_error() =>
            {
                tracing::warn!(id = post.id, %error, "Loom refused a post; trying again next time");
                Ok(Sent::Failed)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Downloads a file of the post `id` and uploads it to Loom as `name`.
    /// One that can't be brought isn't an error: it's left as a link, for
    /// later, or, if Loom refuses it (it's over the limit, which only Loom
    /// knows), out of the post. Loom not working is.
    fn copy_file(&self, id: &str, media: &Media, name: &str) -> Result<CopiedFile, Error> {
        let Some(url) = &media.url else {
            tracing::warn!(id, name, "A file has no address; left out");
            return Ok(CopiedFile::Skipped);
        };
        let file = match self.downloader.download(url) {
            Ok(file) => file,
            Err(media::Error::Temporary(reason)) => {
                tracing::warn!(
                    id,
                    url,
                    reason,
                    "Failed to download a file; trying the post again next time"
                );
                return Ok(CopiedFile::Failed);
            }
            Err(media::Error::Permanent(reason)) => {
                tracing::warn!(id, url, reason, "Can't bring a file; left as a link");
                return Ok(CopiedFile::Linked);
            }
        };
        match self.loom.upload(name, &file.content_type, file.content) {
            Ok(uploaded) => Ok(CopiedFile::Attached(uploaded.id)),
            Err(error @ loom_client::Error::Refused { status, .. })
                if !status.is_server_error() =>
            {
                tracing::error!(id, url, %error, "Loom refused a file; the post won't have it");
                Ok(CopiedFile::Skipped)
            }
            Err(error) => Err(error.into()),
        }
    }
}
