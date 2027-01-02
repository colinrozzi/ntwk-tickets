//! Every ticket, and then each again whenever something happens to it: for a program that acts on tickets
//! as they change, and would otherwise have to ask again and again (`ntwk-tickets show --follow`).
//!
//! What's told is how a ticket stands, and not what happened to it. So nothing is lost when either side starts
//! again: it's told of all of them once more, and there's no place to go on from.

use std::collections::BTreeMap;
use std::time::Duration;

use ntwk_host::theater::id::TheaterId;

use crate::{names, App, Change, Peer, Ticket, PATIENCE};

/// How long nothing more must arrive to be in step
const QUIET: Duration = Duration::from_secs(2);

/// What [`Follower::look`] found
#[derive(Debug, Default)]
pub struct Look {
    /// another node is up, and this one has caught up with it. If not, no tickets are told of: what's here may be old
    pub in_step: bool,
    /// the tickets that are new since the last look, or changed, each as of one moment. All of them, if the core was started again
    pub tickets: Vec<(Ticket, Vec<Change>)>,
}

pub struct Follower<'a> {
    app: &'a App,
    /// the core that was asked last, and how far it had come
    core: Option<TheaterId>,
    now: u64,
    /// every ticket that core has told of: what one goes by depends on them all
    known: BTreeMap<String, Ticket>,
    /// the ones still to be told of
    untold: BTreeMap<String, Vec<Change>>,
    /// who it had caught up with at the last look, if it had
    met: Option<Vec<Peer>>,
}

impl<'a> Follower<'a> {
    pub fn new(app: &'a App) -> Self {
        Follower { app, core: None, now: 0, known: BTreeMap::new(), untold: BTreeMap::new(), met: None }
    }

    /// What's new. It answers at once if nothing is; else it waits until nothing more arrives for a moment, for 10 s at most
    pub async fn look(&mut self) -> Result<Look, String> {
        self.take().await?;
        let peers = self.app.connected().await?;
        if peers.is_empty() {
            self.met = None;
        } else if self.met.as_ref() != Some(&peers) || !self.untold.is_empty() {
            self.met = None;
            // it has no limit of its own while none of them has shown its key
            if tokio::time::timeout(2 * PATIENCE, self.app.settled(QUIET, true)).await.unwrap_or(Ok(Some(false)))? == Some(true) {
                self.met = Some(self.app.connected().await?);
            }
            // what came meanwhile. From another core, it may be a part of what there is
            self.take().await?;
        }
        if self.met.is_none() {
            return Ok(Look::default());
        }
        let mut all: Vec<Ticket> = self.known.values().cloned().collect();
        names::name_tickets(&mut all);
        let tickets = all.into_iter().filter_map(|t| self.untold.remove(&t.id).map(|changes| (t, changes))).collect();
        Ok(Look { in_step: true, tickets })
    }

    /// Ask the core for what's new to this
    async fn take(&mut self) -> Result<(), String> {
        let mut news = self.app.changed(self.now).await?;
        while self.core != Some(news.core) {
            // another one, which has its own count, and may not have read all its node holds
            (self.core, self.now, self.met) = (Some(news.core), 0, None);
            (self.known, self.untold) = Default::default();
            news = self.app.changed(0).await?;
        }
        self.now = news.now;
        for (t, changes) in news.tickets {
            self.untold.insert(t.id.clone(), changes);
            self.known.insert(t.id.clone(), t);
        }
        Ok(())
    }
}

/// How often to look: each costs little while nothing is new
pub const EVERY: Duration = Duration::from_secs(1);
