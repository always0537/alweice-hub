use std::sync::{Arc, Mutex, PoisonError, Weak};

use hub_base::PartEnv;
use hub_base::bus::Bus;
use tokio::sync::watch;

use crate::act::TeamSessions;
use crate::acting::Acting;
use crate::follow::{Follower, FollowerInbox, Following};
use crate::hubs::Hubs;
use crate::live::LiveSessions;

struct Inner {
    is_on: bool,
    acting: Acting,
    hubs: Arc<dyn Hubs>,
    live: Arc<LiveSessions>,
    follower: Follower,
    inbox: Mutex<Option<FollowerInbox>>,
    bus: Weak<Bus>,
    closing: watch::Receiver<bool>,
}

#[derive(Clone)]
pub struct TeamsState(Arc<Inner>);

impl TeamsState {
    pub(crate) fn new(is_on: bool, env: &PartEnv, hubs: Arc<dyn Hubs>) -> TeamsState {
        let live = Arc::new(LiveSessions::default());
        let (follower, inbox) = Follower::new();
        TeamsState(Arc::new(Inner {
            is_on,
            acting: Acting::new(hubs.clone(), live.clone(), follower.clone()),
            hubs,
            live,
            follower,
            inbox: Mutex::new(Some(inbox)),
            bus: Arc::downgrade(&env.bus),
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
    }
}
