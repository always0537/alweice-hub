use std::collections::HashSet;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use hub_live::tool::ToolOutcome;
use hub_machines::machines::datalink::LOCAL;
use hub_machines::push::{NoticeKind, SessionNotice};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::act::ActError;
use crate::acting::Place;
use crate::answers::{MAY_BE_DECIDED, request_id};
use crate::handing::Handing;
use crate::live::{LiveSessions, Seen};
use crate::open::{RESEND_AFTER, TOOL_WAIT, text_of};
use crate::order::Pair;
use crate::session::{HandedBy, WaitsFor};
use crate::state::Inner;

#[cfg(test)]
mod tests;

const ANSWER_WAIT: Duration = TOOL_WAIT.saturating_sub(Duration::from_secs(10));

const ASKED: &str = "The user is asked now. The answer goes straight to the worker, and you will \
     be told the outcome.";
const ALREADY_ASKED: &str = "The user is already being asked. Nothing was changed, and your note \
     was not added.";
const KEEPS_TRYING: &str = "It is not known yet whether the user is asked. The Hub keeps trying: \
     you do not need to do it again.";
const ONLY_THE_USERS: &str = "The user is already being asked. Only the user can answer this, and \
     you will not be told the outcome.";

fn needs_you(lead: &Seen) -> SessionNotice {
    let machine = &lead.place.machine;
    SessionNotice {
        machine: (machine != LOCAL).then(|| machine.clone()),
        session: lead.session.id.clone(),
        title: lead.session.title.clone(),
        kind: NoticeKind::NeedsYou,
        by_user: false,
        again: false,
        quota_until: None,
        for_worker: true,
    }
}

struct Passing {
    pair: Pair,
    request: String,
    note: Option<String>,
    run: String,
}

impl Passing {
    fn key(&self) -> (Place, String) {
        (self.pair.worker.place.clone(), self.request.clone())
    }

    fn is_with_the_user(&self, live: &LiveSessions) -> bool {
        let seen = live.get(&self.pair.worker.place);
        let ask = seen
            .as_ref()
            .and_then(|seen| seen.session.ask(&self.request));
        ask.is_some_and(|ask| ask.by == Some(HandedBy::Lead) && ask.outcome.is_none())
            && live.run_of(&self.pair.worker.place.machine) == self.run
    }

    fn is_still_ours(&self, handing: &Handing) -> bool {
        let live = &handing.changes.live;
        let Pair { lead, worker } = &self.pair;
        let seen = live.get(&worker.place);
        handing.runs_team_of(&lead.place)
            && seen.is_some_and(|seen| seen.session.led_by() == Some(&*lead.session.id))
            && live.run_of(&worker.place.machine) == self.run
    }
}

impl Inner {
    pub(crate) async fn ask_user(self: Arc<Self>, by: &str, args: &Value) -> ToolOutcome {
        match self.pass_on(by, args).await {
            Ok(said) => ToolOutcome::Ok(said.to_string()),
            Err(why) => ToolOutcome::Err(why),
        }
    }

    async fn pass_on(self: &Arc<Self>, by: &str, args: &Value) -> Result<&'static str, String> {
        let pair = self.lead_and_worker(by, args).await?;
        let id = request_id(args)?;
        let note = text_of(args, "note")?;
        if let Some(ask) = pair.worker.session.ask(id) {
            if ask.user_only {
                return Ok(ONLY_THE_USERS);
            }
            if ask.to == WaitsFor::User && ask.outcome.is_none() {
                return Ok(ALREADY_ASKED);
            }
        }
        let passing = Passing {
            run: self.live.run_of(&pair.worker.place.machine),
            pair,
            request: id.to_string(),
            note,
        };
        if !self.passing().insert(passing.key()) {
            return Err(KEEPS_TRYING.to_string());
        }
        let (told, answer) = oneshot::channel();
        let this = self.clone();
        let handing = Handing::new(self.changes.clone(), self.closing.clone());
        let work = handing.clone();
        handing.until_closing(async move {
            let passed = this.until_passed_on(&work, &passing).await;
            this.passing().remove(&passing.key());
            let _ = told.send(passed);
        });
        match tokio::time::timeout(ANSWER_WAIT, answer).await {
            Ok(Ok(passed)) => passed.map(|()| ASKED),
            Ok(Err(_)) | Err(_) => Err(KEEPS_TRYING.to_string()),
        }
    }

    fn passing(&self) -> MutexGuard<'_, HashSet<(Place, String)>> {
        self.passing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn until_passed_on(&self, handing: &Handing, passing: &Passing) -> Result<(), String> {
        let (worker, id) = (&passing.pair.worker.place, &*passing.request);
        let mut may_be_there = false;
        loop {
            let note = passing.note.clone();
            let asked = self.acting.ask_user(worker, id, HandedBy::Lead, note);
            match asked.await {
                Ok(()) => {
                    self.passed_on(passing);
                    return Ok(());
                }
                Err(ActError::Unknown) => may_be_there = true,
                Err(ActError::Offline { .. }) if may_be_there => {}
                Err(why) => return Err(why.to_string()),
            }
            tokio::time::sleep(RESEND_AFTER).await;
            let is_settled =
                |live: &LiveSessions| live.is_whole(&worker.machine) || live.get(worker).is_none();
            self.live.wait_until(is_settled).await;
            if passing.is_with_the_user(&self.live) {
                self.passed_on(passing);
                return Ok(());
            }
            if !passing.is_still_ours(handing) {
                return Err(MAY_BE_DECIDED.to_string());
            }
        }
    }

    fn passed_on(&self, passing: &Passing) {
        let Pair { lead, worker } = &passing.pair;
        let seen = self.live.get(&worker.place);
        let ask = seen
            .as_ref()
            .and_then(|seen| seen.session.ask(&passing.request));
        if ask.and_then(|ask| ask.by) == Some(HandedBy::Hub) {
            return;
        }
        self.decisions
            .lead_passed_on(&worker.place, &passing.request);
        (self.notices.tell)(needs_you(lead));
    }
}
