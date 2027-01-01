use hub_teams::acting::Place;
use tokio::time::{Instant, MissedTickBehavior, interval_at};

use super::Stage;
use super::carry::{Carried, cut_off, is_no_such_run, outcome_of};
use super::outside::MACHINE_GONE;
use super::team::{Progress, Team};
use crate::schedule::{Outcome, Work};

impl Carried {
    fn place(&self) -> Place {
        let session = self.run.session.as_deref().unwrap_or_default();
        Place::new(self.machine(), session)
    }

    pub(super) async fn follow(mut self, was_out_of_sight: bool) {
        let outside = self.runs.outside.clone();
        let (mut news, mut changes) = (outside.run_news(), outside.team_changes());
        let (mut outcome, mut is_to_ask) = (None, true);
        let every = self.runs.look_every;
        let mut ticks = interval_at(Instant::now() + every, every);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let (mut is_back, mut settles_at) = (was_out_of_sight, None);
        loop {
            if is_to_ask && outcome.is_none() {
                let status = outside.status(self.machine(), self.id()).await;
                is_to_ask = status.is_err();
                outcome = match status {
                    Ok(status) => outcome_of(&status),
                    Err(e) => is_no_such_run(&e).then(cut_off),
                };
            }
            if !outside.is_known(self.machine()) {
                return self.has_lost_its_machine().await;
            }
            let team = outside.team(&self.place()).await;
            let team = team.filter(|team| !team.comes_back());
            if team.as_ref().is_none_or(Team::has_stopped_for_now) {
                (is_back, settles_at) = (true, None);
            } else if std::mem::take(&mut is_back) {
                settles_at = Some(Instant::now() + every);
            }
            let has_settled = settles_at.is_none_or(|at: Instant| at <= Instant::now());
            if let Some(team) = team
                && (has_settled || team.progress(outcome.is_some()) != Progress::Over)
                && self.is_through_with(&team, outcome.as_ref()).await
            {
                self.leave().await;
                return outside.forget(self.machine(), self.id()).await;
            }
            tokio::select! {
                _ = ticks.tick() => is_to_ask = true,
                _ = news.changed() => is_to_ask = true,
                _ = changes.changed() => {}
            }
        }
    }

    async fn has_lost_its_machine(mut self) {
        match self.change_kept(|kept| kept.is_over) {
            Some(true) => self.leave().await,
            _ => self.target_is_gone(MACHINE_GONE.to_string()).await,
        }
    }

    async fn is_through_with(&mut self, team: &Team, outcome: Option<&Outcome>) -> bool {
        let progress = team.progress(outcome.is_some());
        self.waits_for_user(progress == Progress::WaitsForUser)
            .await;
        match (progress, outcome) {
            (Progress::Over, Some(outcome)) => {
                self.is_over(outcome).await;
                self.has_ended_what_it_opened(team).await
            }
            _ => false,
        }
    }

    async fn waits_for_user(&mut self, waits: bool) {
        let was = self.change_kept(|kept| kept.waits_for_user.replace(waits));
        if waits && self.run.stage != Stage::WaitingUser {
            self.holds_up_no_more().await;
        } else if was != Some(Some(waits)) {
            self.runs.show(&self.run.schedule).await;
        }
    }

    async fn holds_up_no_more(&mut self) {
        self.run.stage = Stage::WaitingUser;
        self.keep().await;
        self.runs.wake.notify_one();
    }

    async fn is_over(&mut self, outcome: &Outcome) {
        if self.change_kept(|kept| kept.is_over) == Some(true) {
            return;
        }
        self.finish(outcome.clone()).await;
        self.change_kept(|kept| kept.is_over = true);
    }

    async fn has_ended_what_it_opened(&mut self, team: &Team) -> bool {
        if let Work::Session(_) = self.run.config.target.work {
            return true;
        }
        if !team.may_be_ended() {
            if self.run.stage != Stage::WaitingUser {
                self.holds_up_no_more().await;
            }
            return false;
        }
        for worker in team.open_workers() {
            self.end(&worker.place).await;
        }
        if !team.lead_has_ended() {
            self.end(&self.place()).await;
        }
        true
    }

    async fn end(&self, session: &Place) {
        if let Err(e) = self.runs.outside.end(session).await {
            self.runs.schedules.log().error(&format!(
                "Couldn't end session {} of run {}: {e}",
                session.session, self.run.id
            ));
        }
    }
}
