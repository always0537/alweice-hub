use hub_teams::acting::Place;
use hub_teams::live::Seen;
use hub_teams::session::SessionState;
use serde_json::Value;

use crate::SchedulesState;
use crate::schedule::{Report, RunState};

const NOT_BY_A_SCHEDULE: &str = "Only a session that a schedule opened can report.";
const BAD_RESULT: &str = "\"result\" must be \"done\", \"nothing\" or \"failed\".";
const BAD_SUMMARY: &str = "\"summary\" must say in one sentence what came of it.";
const NOTED: &str = "Noted. This session is closed when your turn ends.";

fn result_of(args: &Value) -> Result<RunState, String> {
    match args["result"].as_str() {
        Some("done") => Ok(RunState::Done),
        Some("nothing") => Ok(RunState::Nothing),
        Some("failed") => Ok(RunState::Failed),
        _ => Err(BAD_RESULT.to_string()),
    }
}

fn summary_of(args: &Value) -> Result<String, String> {
    let summary = args["summary"].as_str().unwrap_or_default().trim();
    match summary.is_empty() {
        true => Err(BAD_SUMMARY.to_string()),
        false => Ok(summary.to_string()),
    }
}

fn is_open(seen: &Seen) -> bool {
    seen.session.state != SessionState::Ended
}

fn is_in_a_turn(seen: &Seen) -> bool {
    is_open(seen) && seen.session.turn_running
}

impl SchedulesState {
    pub(crate) async fn take_report(&self, by: Seen, args: &Value) -> Result<String, String> {
        let schedule = by.session.schedule.ok_or(NOT_BY_A_SCHEDULE)?;
        let report = Report {
            run: schedule.run,
            session: by.session.id,
            result: result_of(args)?,
            summary: summary_of(args)?,
        };
        let reported = self.report(&schedule.id, report).await;
        reported.map_err(|e| self.internal("schedule tools", e).message)?;
        self.end_after_its_turn(by.place);
        Ok(NOTED.to_string())
    }

    fn end_after_its_turn(&self, session: Place) {
        let (this, mut closing) = (self.clone(), self.closing());
        tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = closing.wait_for(|closing| *closing) => {}
                () = this.end_with_its_workers(&session) => {}
            }
        });
    }

    async fn end_with_its_workers(&self, session: &Place) {
        let live = self.0.teams.live();
        live.wait_until(|live| !live.get(session).is_some_and(|seen| is_in_a_turn(&seen)))
            .await;
        let of_session = |seen: &Seen| seen.session.led_by() == Some(&session.session);
        let workers = live.all().into_iter().filter(of_session);
        for open in workers.chain(live.get(session)).filter(is_open) {
            self.end(&open.place).await;
        }
    }

    async fn end(&self, session: &Place) {
        if let Err(e) = self.0.teams.acting().end(session).await {
            let session = &session.session;
            self.log()
                .error(&format!("Couldn't end session {session}: {e}"));
        }
    }
}

#[cfg(test)]
mod tests;
