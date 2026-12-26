//! Sending posts to Loom, keeping track of how far it got.

use std::io::{self, IsTerminal};

use loom_client::Loom;

use crate::{
    config::Config,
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
    pub account: &'a Account,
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

/// What happened to a post.
enum Sent {
    Created,
    Replaced,
    Skipped,
    /// Loom refused it.
    Failed,
}

impl Counts {
    fn add(&mut self, sent: &Sent) {
        *match sent {
            Sent::Created => &mut self.created,
            Sent::Replaced => &mut self.replaced,
            Sent::Skipped => &mut self.skipped,
            Sent::Failed => &mut self.failed,
        } += 1;
    }
}

impl Sync<'_> {
    /// Sends the posts left from before. The ones that fail again stay for
    /// the next time; the ones gone from the server don't.
    pub fn send_pending(&self, state: &mut State, counts: &mut Counts) -> Result<(), Error> {
        for id in state.pending.clone() {
            let sent = match self.server.post(&id) {
                Ok(post) => self.send(&post)?,
                Err(server::Error::Refused { status, .. }) if status.as_u16() == 404 => {
                    tracing::warn!(id, "The post is gone from the server; left out");
                    Sent::Skipped
                }
                Err(error @ server::Error::Refused { .. }) => {
                    tracing::warn!(id, %error, "Failed to get a post; trying again next time");
                    Sent::Failed
                }
                Err(error) => return Err(error.into()),
            };
            if !matches!(sent, Sent::Failed) {
                state.pending.retain(|pending| *pending != id);
                state.save(self.name)?;
            }
            counts.add(&sent);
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
        let show_progress = io::stderr().is_terminal() && !posts.is_empty();
        for (index, post) in posts.iter().enumerate() {
            if show_progress {
                eprint!("\r{}/{} ", index + 1, posts.len());
            }
            let sent = self.send(post)?;
            if matches!(sent, Sent::Failed) {
                state.pending.push(post.id.clone());
            }
            state.last = Some(post.id.clone());
            // Going over a skipped post again is harmless, so it's not worth
            // a write.
            if !matches!(sent, Sent::Skipped) {
                state.save(self.name)?;
            }
            counts.add(&sent);
        }
        if show_progress {
            eprintln!();
        }
        Ok(state.save(self.name)?)
    }

    /// Sends a post, if it's one to bring. Loom refusing it isn't an error,
    /// since the others may work; Loom not working is.
    fn send(&self, post: &Post) -> Result<Sent, Error> {
        if !post.is_wanted(self.account, self.config.replies) {
            return Ok(Sent::Skipped);
        }
        let content = post.content(self.server.host());
        if content.is_empty() {
            tracing::warn!(id = post.id, "The post is empty; left out");
            return Ok(Sent::Skipped);
        }
        let entry = loom_client::Entry {
            occurred_at: &post.created_at,
            thread: &self.config.thread,
            content: &content,
            attachments: &[],
            location: None,
            source_url: post.url.as_deref(),
        };
        match self.loom.put(self.source, &post.id, &entry) {
            Ok(true) => Ok(Sent::Created),
            Ok(false) => Ok(Sent::Replaced),
            Err(error @ loom_client::Error::Refused { status, .. })
                if !status.is_server_error() =>
            {
                tracing::warn!(id = post.id, %error, "Loom refused a post; trying again next time");
                Ok(Sent::Failed)
            }
            Err(error) => Err(error.into()),
        }
    }
}
