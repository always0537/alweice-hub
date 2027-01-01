use hub_teams::acting::Place;
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep_until};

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

    pub(super) async fn follow(mut self) {
        let outside = self.runs.outside.clone();
        let (mut news, mut changes) = (outside.run_news(), outside.team_changes());
        let (mut outcome, mut is_to_ask) = (None, true);
        let every = self.runs.look_every;
        let mut ticks = interval_at(Instant::now() + every, every);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut quiet_since: Option<Instant> = None;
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
            let progress = team.as_ref().map(|team| team.progress(outcome.is_some()));
            let is_quiet = progress == Some(Progress::Quiet);
            quiet_since = is_quiet.then(|| quiet_since.unwrap_or_else(Instant::now));
            let is_quiet_for_long = quiet_since.is_some_and(|since| since.elapsed() >= every);
            if let (Some(team), Some(outcome)) = (&team, &outcome)
                && (is_quiet_for_long || !team.has_workers())
            {
                self.is_over(outcome).await;
                if self.has_nothing_to_end() || (is_quiet_for_long && !team.has_background()) {
                    self.end_what_it_opened(team).await;
                    self.leave().await;
                    return outside.forget(self.machine(), self.id()).await;
                }
            }
            if let Some(progress) = progress {
                self.waits_for_user(progress == Progress::WaitsForUser)
                    .await;
            }
            let quiet_for_long_at = quiet_since.filter(|_| !is_quiet_for_long);
            let quiet_for_long_at = quiet_for_long_at.map(|since| since + every);
            tokio::select! {
                _ = ticks.tick() => is_to_ask = true,
                _ = news.changed() => is_to_ask = true,
                _ = changes.changed() => {}
                () = sleep_until(quiet_for_long_at.unwrap_or_else(Instant::now)),
                    if quiet_for_long_at.is_some() => {}
            }
        }
    }

    async fn has_lost_its_machine(mut self) {
        match self.change_kept(|kept| kept.is_over) {
            Some(true) => self.leave().await,
            _ => self.target_is_gone(MACHINE_GONE.to_string()).await,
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
        self.holds_up_no_more().await;
    }

    fn has_nothing_to_end(&self) -> bool {
        matches!(self.run.config.target.work, Work::Session(_))
    }

    async fn end_what_it_opened(&self, team: &Team) {
        if self.has_nothing_to_end() {
            return;
        }
        for worker in team.open_workers() {
            self.end(&worker.place).await;
        }
        if !team.lead_has_ended() {
            self.end(&self.place()).await;
        }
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
