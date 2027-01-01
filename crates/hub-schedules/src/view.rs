use jiff::tz::TimeZone;
use serde::Serialize;

use crate::schedule::{LastCheck, LastRun, Now, RunState, Schedule, Work};
use crate::times::When;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PausedView {
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastRunView {
    pub at: i64,
    pub late: bool,
    pub state: RunState,
    pub why: Option<String>,
    pub session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleView {
    pub id: String,
    pub name: String,
    pub task: String,
    pub cron: Option<String>,
    pub at: Option<String>,
    pub next_at: Option<i64>,
    pub machine: String,
    pub machine_name: String,
    pub session: Option<String>,
    pub cwd: Option<String>,
    pub agent_id: Option<String>,
    pub agent_name: Option<String>,
    pub model: Option<String>,
    pub script: Option<Vec<String>>,
    pub script_minutes: u32,
    pub paused: Option<PausedView>,
    pub now: Option<Now>,
    pub last_check: Option<LastCheck>,
    pub last_run: Option<LastRunView>,
}

pub(crate) struct Around<'a> {
    pub at: i64,
    pub zone: &'a TimeZone,
    pub now: Option<Now>,
    pub machine_name: Option<String>,
}

impl From<&LastRun> for LastRunView {
    fn from(last: &LastRun) -> LastRunView {
        LastRunView {
            at: last.at,
            late: last.late,
            state: last.state,
            why: last.why.clone(),
            session: last.session.clone(),
        }
    }
}

impl ScheduleView {
    pub(crate) fn of(schedule: &Schedule, around: Around) -> ScheduleView {
        let (cron, at) = match schedule.when.clone() {
            When::Cron(cron) => (Some(cron), None),
            When::At(at) => (None, Some(at)),
        };
        let (mut session, mut cwd, mut agent_id) = (None, None, None);
        let (mut agent_name, mut model) = (None, None);
        match schedule.target.work.clone() {
            Work::Session(id) => session = Some(id),
            Work::Folder {
                cwd: folder,
                agent_id: id,
                agent_name: name,
                model: of_agent,
            } => {
                (cwd, agent_id, agent_name) = (Some(folder), Some(id), Some(name));
                model = of_agent;
            }
        }
        let next_at = match schedule.paused {
            Some(_) => None,
            None => schedule.when.next(around.at, around.zone),
        };
        let paused = schedule.paused.as_ref();
        let has_script = schedule.script.is_some();
        let stored_name = || schedule.target.machine_name.clone();
        ScheduleView {
            id: schedule.id.clone(),
            name: schedule.name.clone(),
            task: schedule.task.clone(),
            cron,
            at,
            next_at,
            machine: schedule.target.machine.clone(),
            machine_name: around.machine_name.unwrap_or_else(stored_name),
            session,
            cwd,
            agent_id,
            agent_name,
            model,
            script: schedule.script.clone(),
            script_minutes: schedule.script_minutes,
            paused: paused.map(|paused| PausedView {
                why: paused.why.clone(),
            }),
            now: around.now,
            last_check: schedule.last_check.clone().filter(|_| has_script),
            last_run: schedule.last_run().map(LastRunView::from),
        }
    }
}
