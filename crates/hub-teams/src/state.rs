use std::sync::{Arc, Mutex, PoisonError, Weak};

use hub_base::PartEnv;
use hub_base::bus::Bus;
use hub_base::log::Log;
use hub_machines::messages::Sight;
use tokio::sync::watch;

use crate::act::TeamSessions;
use crate::acting::Acting;
use crate::changes::TeamChanges;
use crate::check::{Check, Duties, Hub};
use crate::follow::{Follower, FollowerInbox, Following};
use crate::hubs::Hubs;
use crate::live::LiveSessions;
use crate::sight::TeamSight;
use crate::turns::Turns;

pub(crate) struct Inner {
    is_on: bool,
    pub own: Hub,
    acting: Arc<Acting>,
    pub hubs: Arc<dyn Hubs>,
    pub live: Arc<LiveSessions>,
    pub follower: Follower,
    inbox: Mutex<Option<FollowerInbox>>,
    turns: Arc<Turns>,
    changes: Arc<TeamChanges>,
    duties: Arc<dyn Duties>,
    bus: Weak<Bus>,
    log: Log,
    closing: watch::Receiver<bool>,
}

#[derive(Clone)]
pub struct TeamsState(Arc<Inner>);

impl TeamsState {
    pub(crate) fn new(
        is_on: bool,
        env: &PartEnv,
        own: Hub,
        hubs: Arc<dyn Hubs>,
        duties: Arc<dyn Duties>,
    ) -> TeamsState {
        let live = Arc::new(LiveSessions::default());
        let (follower, inbox) = Follower::new();
        let acting = Arc::new(Acting::new(hubs.clone(), live.clone(), follower.clone()));
        let turns = Arc::<Turns>::default();
        let changes = TeamChanges {
            own: own.clone(),
            live: live.clone(),
            hubs: hubs.clone(),
            acting: acting.clone(),
            follower: follower.clone(),
            turns: turns.clone(),
            unfinished: Mutex::default(),
        };
        TeamsState(Arc::new(Inner {
            is_on,
            own,
            acting,
            hubs,
            live,
            follower,
            inbox: Mutex::new(Some(inbox)),
            turns,
            changes: Arc::new(changes),
            duties,
            bus: Arc::downgrade(&env.bus),
            log: env.log.clone(),
            closing: env.closing.clone(),
        }))
    }

    pub fn is_on(&self) -> bool {
        self.0.is_on
    }

    pub fn acting(&self) -> &Acting {
        &self.0.acting
    }

    pub fn live(&self) -> &LiveSessions {
        &self.0.live
    }

    pub(crate) fn changes(&self) -> Arc<TeamChanges> {
        self.0.changes.clone()
    }

    pub(crate) fn log(&self) -> &Log {
        &self.0.log
    }

    pub(crate) fn sight(&self) -> Arc<dyn Sight> {
        Arc::new(TeamSight(Arc::downgrade(&self.0)))
    }

    pub async fn caught_up(&self) {
        self.0.follower.caught_up().await;
    }

    pub fn start(&self, here: Arc<dyn TeamSessions>) {
        let inner = &self.0;
        let mut inbox = inner.inbox.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(inbox) = inbox.take() else {
            return;
        };
        inner.acting.set_here(here.clone());
        let following = Following {
            live: inner.live.clone(),
            here,
            hubs: inner.hubs.clone(),
            bus: inner.bus.clone(),
            follower: inner.follower.clone(),
            closing: inner.closing.clone(),
        };
        tokio::spawn(following.run(inbox));
        let check = Check {
            own: inner.own.clone(),
            live: inner.live.clone(),
            hubs: inner.hubs.clone(),
            acting: inner.acting.clone(),
            follower: inner.follower.clone(),
            turns: inner.turns.clone(),
            duties: inner.duties.clone(),
            log: inner.log.clone(),
            closing: inner.closing.clone(),
        };
        tokio::spawn(Arc::new(check).run());
    }
}
