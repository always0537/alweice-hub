use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{MutexGuard, PoisonError};

use futures_util::future::join_all;
use hub_agent_base::session::{self, LeftHow, Mail, MailFrom, MailKind, ReportState};
use hub_base::error::ApiError;
use ulid::Ulid;

use super::{Failed, TeamChanges, again_if_lost, bad_lead, cant_change, is_gone};
use crate::act::{Report, TeamMail};
use crate::acting::Place;
use crate::check::Everyone;
use crate::live::Seen;
use crate::session::Member;

#[cfg(test)]
mod tests;

const NOW_A_WORKER: &str =
    "You are now a worker of this session. Your questions and results go to it.";

#[derive(Debug, Clone)]
pub(crate) struct Notice {
    to: Place,
    title: String,
    mail: TeamMail,
}

#[derive(Debug, Default)]
pub(crate) struct Unfinished {
    leads: BTreeSet<Place>,
    notices: Vec<Notice>,
}

#[derive(Debug, Clone)]
pub(crate) struct LeadChange {
    worker: Seen,
    from: Option<Seen>,
    to: Option<Seen>,
    wakes_the_lead_before: bool,
    action: Ulid,
}

pub(crate) type Unsure = HashMap<String, (LeadChange, Report)>;

struct Moving {
    sessions: Vec<Seen>,
    from: Option<Seen>,
    to: Option<Seen>,
}

pub(super) fn report_mail(state: ReportState, from: MailFrom, last: Option<Report>) -> Mail {
    let (reason, background, user_said, reply) = match last {
        Some(last) => (last.reason, last.background, last.user_said, last.reply),
        None => (None, 0, Vec::new(), None),
    };
    Mail {
        kind: Some(MailKind::Report),
        report: Some(session::Report {
            state,
            reason,
            background: background as usize,
            user_said,
        }),
        ..Mail::new(from, reply.unwrap_or_default())
    }
}

fn is_lead_of(lead: Option<&Seen>, worker: &Seen) -> bool {
    let its_lead = worker.session.lead.as_ref().map(|lead| &lead.session);
    its_lead == lead.map(|lead| &lead.session.id)
}

impl TeamChanges {
    pub(crate) async fn move_session(
        &self,
        session: &Place,
        to: Option<&Place>,
    ) -> Result<Vec<Failed>, ApiError> {
        self.follower.caught_up().await;
        let _turns = self.turns_of(|| self.leads_in(session, to)).await;
        let moving = self.moving(session, to)?;
        self.check_move(&moving).await?;
        let mut unfinished = self.take_unfinished(&session.session);
        self.look_at_unsure(&mut unfinished);
        let mut failed = self.change_leads(&moving, &mut unfinished).await;
        unfinished.leads.extend(to.cloned());
        failed.extend(self.settle_teams(&mut unfinished).await);
        failed.extend(self.give_notices(&mut unfinished).await);
        self.keep_unfinished(&session.session, unfinished);
        Ok(failed)
    }

    fn leads_in(&self, session: &Place, to: Option<&Place>) -> BTreeSet<String> {
        let lead = self.live.get(session).and_then(|seen| seen.session.lead);
        let from = lead.map_or_else(|| session.session.clone(), |lead| lead.session);
        let to = to.map(|to| to.session.clone());
        to.into_iter().chain([from]).collect()
    }

    fn moving(&self, session: &Place, to: Option<&Place>) -> Result<Moving, ApiError> {
        let moved = self.find(session)?;
        let to = to.map(|to| self.find(to)).transpose()?;
        if let Some(to) = &to
            && (to.session.lead.is_some() || to.place == *session)
        {
            return Err(bad_lead());
        }
        let everyone = self.everyone();
        let from = moved.session.lead.as_ref().and_then(|lead| {
            let mut seen = everyone.seen.iter();
            seen.find(|seen| seen.session.id == lead.session).cloned()
        });
        let sessions = if is_lead_of(to.as_ref(), &moved) {
            Vec::new()
        } else {
            let workers = everyone.workers_of(session).cloned();
            workers.chain([moved]).collect()
        };
        Ok(Moving { sessions, from, to })
    }

    async fn check_move(&self, moving: &Moving) -> Result<(), ApiError> {
        let Some(moved) = moving.sessions.last() else {
            return Ok(());
        };
        let everyone = self.everyone();
        let mut away = self.not_seen(&everyone, moved.session.team.as_ref());
        if let (Some(lead), None) = (&moved.session.lead, &moving.from) {
            away.extend(self.why_out_of_reach(&everyone, lead));
        }
        if let Some(why) = away.pop() {
            return Err(cant_change(why));
        }
        let leads = moving.from.iter().chain(&moving.to);
        let all: Vec<&Seen> = moving.sessions.iter().chain(leads).collect();
        self.check_changeable(&all).await
    }

    async fn change_leads(&self, moving: &Moving, unfinished: &mut Unfinished) -> Vec<Failed> {
        let Some((moved, workers)) = moving.sessions.split_last() else {
            return Vec::new();
        };
        let action = Ulid::new();
        unfinished.leads.insert(moved.place.clone());
        let from = moving.from.iter().map(|from| from.place.clone());
        unfinished.leads.extend(from);

        let its_workers = workers.iter().map(|worker| {
            self.change_lead(LeadChange {
                worker: worker.clone(),
                from: Some(moved.clone()),
                to: moving.to.clone(),
                wakes_the_lead_before: false,
                action,
            })
        });
        let mut failed = Vec::new();
        for changed in join_all(its_workers).await {
            match changed {
                Ok(notices) => unfinished.notices.extend(notices),
                Err(e) => failed.push(e),
            }
        }
        if !failed.is_empty() {
            let title = &moved.session.title;
            let why = "Its workers have to be moved first.";
            failed.push(Failed::new(&moved.place, title, why));
            return failed;
        }
        let change = LeadChange {
            worker: moved.clone(),
            from: moving.from.clone(),
            to: moving.to.clone(),
            wakes_the_lead_before: true,
            action,
        };
        match self.change_lead(change).await {
            Ok(notices) => unfinished.notices.extend(notices),
            Err(e) => failed.push(e),
        }
        failed
    }

    async fn change_lead(&self, change: LeadChange) -> Result<Vec<Notice>, Failed> {
        let everyone = self.everyone();
        let (place, title) = (&change.worker.place, &change.worker.session.title);
        let failed = |e| Failed::of(place, title, e);
        let last = self.report_of(place).await.map_err(failed)?;
        let to = change.to.as_ref();
        let lead = to.map(|to| self.as_member(&everyone, to)).transpose()?;
        let set = again_if_lost(|| self.acting.set_lead(place, lead.clone()));
        match set.await {
            Ok(now) => {
                self.unsure().remove(&place.session);
                let no = now.report.map_or(0, |report| report.no);
                Ok(self.notices_of(change, last, no))
            }
            Err(e) => {
                let failed = failed(e);
                let id = place.session.clone();
                self.unsure().insert(id, (change, last));
                Err(failed)
            }
        }
    }

    fn unsure(&self) -> MutexGuard<'_, Unsure> {
        self.unsure.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn look_at_unsure(&self, unfinished: &mut Unfinished) {
        let everyone = self.everyone();
        let unsure = std::mem::take(&mut *self.unsure());
        for (id, (change, last)) in unsure {
            let mut seen = everyone.seen.iter();
            let Some(now) = seen.find(|seen| seen.place == change.worker.place) else {
                continue;
            };
            if !everyone.is_known(&self.live, now) {
                self.unsure().insert(id, (change, last));
            } else if is_lead_of(change.to.as_ref(), now) {
                let leads = change.from.iter().chain(&change.to);
                unfinished
                    .leads
                    .extend(leads.map(|lead| lead.place.clone()));
                unfinished.leads.insert(change.worker.place.clone());
                let no = now.session.report.map_or(0, |report| report.no);
                let notices = self.notices_of(change, last, no);
                unfinished.notices.extend(notices);
            }
        }
    }

    fn notices_of(&self, change: LeadChange, last: Report, no: i64) -> Vec<Notice> {
        let everyone = self.everyone();
        let LeadChange { worker, action, .. } = &change;
        let id = &worker.session.id;
        let about = self.mail_from(&everyone, worker);
        let mut notices = Vec::new();
        if let Some(from) = &change.from {
            let how = LeftHow::Moved;
            let state = ReportState::Left { how };
            notices.push(Notice::new(
                from,
                format!("{id}:{}:left:{action}", last.no),
                report_mail(state, about.clone(), Some(last.clone())),
                change.wakes_the_lead_before,
            ));
        }
        if let Some(to) = &change.to {
            notices.push(Notice::new(
                to,
                format!("{id}:{no}:joined:{action}"),
                report_mail(ReportState::Joined, about, Some(last)),
                true,
            ));
            let from_lead = Mail {
                kind: Some(MailKind::Lead),
                ..Mail::new(self.mail_from(&everyone, to), NOW_A_WORKER)
            };
            let letter = format!("{id}:{no}:lead:{action}");
            notices.push(Notice::new(worker, letter, from_lead, false));
        }
        notices
    }

    fn as_member(&self, everyone: &Everyone, lead: &Seen) -> Result<Member, Failed> {
        let hub = everyone.hubs.get(&lead.place.machine).ok_or_else(|| {
            let why = "Its machine is not on the list any more.";
            Failed::new(&lead.place, &lead.session.title, why)
        })?;
        Ok(Member {
            session: lead.session.id.clone(),
            hub: hub.id.clone(),
            title: lead.session.title.clone(),
            machine: hub.machine.clone(),
        })
    }

    async fn settle_teams(&self, unfinished: &mut Unfinished) -> Vec<Failed> {
        let mut failed = Vec::new();
        for lead in std::mem::take(&mut unfinished.leads) {
            if let Err(e) = self.settle_team(&lead).await {
                failed.push(e);
                unfinished.leads.insert(lead);
            }
        }
        failed
    }

    async fn give_notices(&self, unfinished: &mut Unfinished) -> Vec<Failed> {
        let mut to_each: BTreeMap<Place, Vec<Notice>> = BTreeMap::new();
        let mut notices = std::mem::take(&mut unfinished.notices);
        notices.retain(|notice| self.still_holds(notice));
        for notice in notices {
            to_each.entry(notice.to.clone()).or_default().push(notice);
        }
        let given = to_each.into_values().map(|notices| self.give(notices));
        let mut failed = Vec::new();
        for (left, e) in join_all(given).await {
            unfinished.notices.extend(left);
            failed.extend(e);
        }
        failed
    }

    fn still_holds(&self, notice: &Notice) -> bool {
        let mail = &notice.mail.mail;
        if mail.kind != Some(MailKind::Lead) {
            return true;
        }
        let lead = self.live.get(&notice.to).and_then(|seen| seen.session.lead);
        lead.is_some_and(|lead| lead.session == mail.from.session)
    }

    async fn give(&self, notices: Vec<Notice>) -> (Vec<Notice>, Option<Failed>) {
        for (i, notice) in notices.iter().enumerate() {
            match self.tell(&notice.to, &notice.mail).await {
                Ok(()) => {}
                Err(e) if is_gone(&e) => return (Vec::new(), None),
                Err(e) => {
                    let failed = Failed::of(&notice.to, &notice.title, e);
                    return (notices[i..].to_vec(), Some(failed));
                }
            }
        }
        (Vec::new(), None)
    }

    fn unfinished(&self) -> MutexGuard<'_, HashMap<String, Unfinished>> {
        let unfinished = self.unfinished.lock();
        unfinished.unwrap_or_else(PoisonError::into_inner)
    }

    fn take_unfinished(&self, session: &str) -> Unfinished {
        self.unfinished().remove(session).unwrap_or_default()
    }

    fn keep_unfinished(&self, session: &str, unfinished: Unfinished) {
        if !unfinished.leads.is_empty() || !unfinished.notices.is_empty() {
            self.unfinished().insert(session.to_string(), unfinished);
        }
    }
}

impl Notice {
    fn new(to: &Seen, id: String, mail: Mail, wake: bool) -> Notice {
        Notice {
            to: to.place.clone(),
            title: to.session.title.clone(),
            mail: TeamMail {
                id,
                mail,
                wake,
                start: false,
            },
        }
    }
}
