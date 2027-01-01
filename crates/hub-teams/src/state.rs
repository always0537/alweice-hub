use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use hub_base::PartEnv;
use hub_base::bus::Bus;
use hub_base::log::Log;
use hub_live::tool::AgentTool;
use hub_machines::messages::{InboxError, Messages, Reached, Sight};
use hub_machines::push::NoticeGate;
use tokio::sync::{Notify, watch};

use crate::act::TeamSessions;
use crate::acting::{Acting, Place};
use crate::changes::{TeamChanges, duties};
use crate::check::{Check, Hub};
use crate::decisions::Decisions;
use crate::follow::{Follower, FollowerInbox, Following};
use crate::hubs::{Hubs, Machine};
use crate::live::LiveSessions;
use crate::notices::{Notices, TeamGate, Tell};
use crate::sight::{Around, TeamSight};
use crate::tools;
use crate::turns::Turns;

pub(crate) struct Inner {
    pub own: Hub,
    pub acting: Arc<Acting>,
    pub hubs: Arc<dyn Hubs>,
    pub live: Arc<LiveSessions>,
    pub follower: Follower,
    pub inbox: Mutex<Option<FollowerInbox>>,
    pub turns: Arc<Turns>,
    pub changes: Arc<TeamChanges>,
    pub notices: Arc<Notices>,
    pub decisions: Decisions,
    pub passing: Mutex<HashSet<(Place, String)>>,
    pub bus: Weak<Bus>,
    pub log: Log,
    pub closing: watch::Receiver<bool>,
}

#[derive(Clone)]
pub struct TeamsState(Arc<Inner>);

impl TeamsState {
    pub(crate) fn new(env: &PartEnv, own: Hub, hubs: Arc<dyn Hubs>, tell: Tell) -> TeamsState {
        let live = Arc::new(LiveSessions::default());
        let (follower, inbox) = Follower::new();
        let acting = Arc::new(Acting::new(
            &own.id,
            hubs.clone(),
            live.clone(),
            follower.clone(),
        ));
        let turns = Arc::<Turns>::default();
        let changes = Arc::new(TeamChanges {
            own: own.clone(),
            live: live.clone(),
            hubs: hubs.clone(),
            acting: acting.clone(),
            follower: follower.clone(),
            turns: turns.clone(),
            log: env.log.clone(),
            unfinished: Mutex::default(),
            unsure: Mutex::default(),
            undone: Mutex::default(),
        });
        let decisions = Decisions::new(changes.clone(), env.closing.clone());
        let notices = Notices {
            own: own.id.clone(),
            live: live.clone(),
            follower: follower.clone(),
            acting: acting.clone(),
            turns: turns.clone(),
            tell,
            log: env.log.clone(),
            leads: Mutex::default(),
            wake: Notify::new(),
        };
        TeamsState(Arc::new(Inner {
            own,
            acting,
            hubs,
            live,
            follower,
            inbox: Mutex::new(Some(inbox)),
            turns,
            notices: Arc::new(notices),
            changes,
            decisions,
            passing: Mutex::default(),
            bus: Arc::downgrade(&env.bus),
            log: env.log.clone(),
            closing: env.closing.clone(),
        }))
    }

    pub fn acting(&self) -> &Acting {
        &self.0.acting
    }

    pub fn live(&self) -> &LiveSessions {
        &self.0.live
    }

    pub fn machine(&self, id: &str) -> Result<Machine, String> {
        self.0.machine(id)
    }

    pub fn machine_named(&self, name: &str) -> Result<Machine, String> {
        self.0.machine_named(name)
    }

    pub async fn around(&self) -> Result<Around, InboxError> {
        self.0.around().await
    }

    pub(crate) fn changes(&self) -> Arc<TeamChanges> {
        self.0.changes.clone()
    }

    pub(crate) fn log(&self) -> &Log {
        &self.0.log
    }

    pub fn tools(&self, messages: &Arc<Messages>) -> Vec<Arc<dyn AgentTool>> {
        tools::given(&Arc::downgrade(messages))
    }

    pub(crate) fn sight(&self) -> Arc<dyn Sight> {
        Arc::new(TeamSight(Arc::downgrade(&self.0)))
    }

    pub(crate) fn notice_gate(&self) -> Arc<dyn NoticeGate> {
        Arc::new(TeamGate(Arc::downgrade(&self.0)))
    }

    pub async fn reach(&self, machine: &str, within: Option<Duration>) -> Reached {
        self.0.reach(machine, within).await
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
        let duties = duties(&inner.changes, &inner.decisions, &inner.closing);
        let following = Following {
            live: inner.live.clone(),
            here,
            hubs: inner.hubs.clone(),
            bus: inner.bus.clone(),
            follower: inner.follower.clone(),
            duties: duties.clone(),
            closing: inner.closing.clone(),
        };
        tokio::spawn(following.run(inbox));
        tokio::spawn(inner.notices.clone().run(inner.closing.clone()));
        let check = Check {
            own: inner.own.clone(),
            live: inner.live.clone(),
            hubs: inner.hubs.clone(),
            acting: inner.acting.clone(),
            follower: inner.follower.clone(),
            turns: inner.turns.clone(),
            duties,
            log: inner.log.clone(),
            closing: inner.closing.clone(),
        };
        tokio::spawn(Arc::new(check).run());
    }
}
