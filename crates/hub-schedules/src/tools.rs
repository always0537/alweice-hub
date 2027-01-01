use std::sync::{Arc, Weak};

use async_trait::async_trait;
use hub_live::tool::{AgentTool, ToolContext, ToolError, ToolOutcome, ToolPrep};
use hub_machines::messages::{Messages, NO_ANSWER, OwnerTools};
use hub_teams::TOOL_WAIT;
use serde::Serialize;
use serde_json::{Value, json};

use crate::SchedulesState;
use crate::caller::Caller;
use crate::schedule::{Button, Schedule};
use crate::state::{Edit, Inner, NewSchedule};
use crate::view::ScheduleView;
use crate::wish::Wish;

#[cfg(test)]
pub(crate) mod tests;

const LIST: &str = "list_schedules";
const CREATE: &str = "create_schedule";
const UPDATE: &str = "update_schedule";
const DELETE: &str = "delete_schedule";
const CONTROL: &str = "control_schedule";
const REPORT: &str = "report_schedule_run";

const MAY_BE_DONE: &str =
    "It is not known whether that was done. Check list_schedules before you try again.";
const SHUTTING_DOWN: &str = "Alweice Hub is shutting down.";
const NO_SCHEDULE: &str = "No such schedule in list_schedules.";
const BAD_ACTION: &str = "\"action\" must be \"run\", \"pause\" or \"resume\".";
const DELETED: &str = "Deleted.";
const SCRIPT_MINUTES: u32 = 5;

struct ScheduleTool {
    name: &'static str,
    description: &'static str,
    input_schema: Value,
    if_unanswered: &'static str,
    only_of_schedules: bool,
    messages: Weak<Messages>,
}

pub(crate) fn given(messages: &Weak<Messages>) -> Vec<Arc<dyn AgentTool>> {
    let given = all(messages).into_iter();
    given.map(|tool| Arc::new(tool) as _).collect()
}

fn fields() -> Value {
    json!({
        "name": {"type": "string", "description": "What to call the schedule, at most 200 characters"},
        "task": {"type": "string", "description": "What the agent is to do each time, at most 64 KB. A new session knows nothing else, so put everything it needs into it"},
        "cron": {"type": "string", "description": "When it runs again and again, in the local time of the user's Hub: 5 fields, minute hour day month weekday, like \"30 8 * * 1-5\". When day and weekday are both set, either is enough. Give this or \"at\", not both"},
        "at": {"type": "string", "description": "When it runs one single time, in the local time of the user's Hub, like 2027-01-02T18:00. The schedule is gone once that is done"},
        "session": {"type": "string", "description": "The session to wake up each time: an id from list_sessions, or \"me\" for this session. Give this or \"folder\", not both"},
        "folder": {"type": "string", "description": "The absolute path of the folder to open a new session in each time. A worker cannot use this"},
        "machine": {"type": "string", "description": "With \"folder\": the name of a machine from list_agents. Without it: the machine of this session"},
        "agent": {"type": "string", "description": "With \"folder\": the name of an agent from list_agents. Without it: the default agent of the machine"},
        "model": {"type": "string", "description": "With \"folder\": a model of that agent, by id or name. Without it: the one a new session gets"},
        "script": {"type": ["array", "null"], "items": {"type": "string"}, "description": "A program to run first, with its arguments, like [\"uv\", \"run\", \"poll.py\"]; no shell reads it. The agent is only woken when the script ends well and wrote something to stdout, which the agent then gets with the task. So write the script's log to stderr, and nothing to stdout when there is nothing to do"},
        "scriptMinutes": {"type": "integer", "minimum": 1, "description": "How many minutes the script may take. Without it: 5"},
    })
}

fn all(messages: &Weak<Messages>) -> [ScheduleTool; 6] {
    let schedule =
        json!({"type": "string", "description": "The id of the schedule, from list_schedules"});
    let mut to_update = fields();
    to_update["schedule"] = schedule.clone();
    let tool = |name, description, input_schema| ScheduleTool {
        name,
        description,
        input_schema,
        if_unanswered: MAY_BE_DONE,
        only_of_schedules: false,
        messages: messages.clone(),
    };
    [
        ScheduleTool {
            if_unanswered: NO_ANSWER,
            ..tool(
                LIST,
                "List the schedules of Alweice Hub: what each one does, when it comes next (\"nextAt\", in seconds since 1970), whether it is paused and why, and how its last run went. A worker only sees those for itself, its lead and the other workers of its lead.",
                json!({"type": "object", "properties": {}}),
            )
        },
        tool(
            CREATE,
            "Let Alweice Hub have an agent do something at set times: wake up a session, or open a new session in a folder. Use this when the user wants something done later, or again and again. The Hub keeps the schedule: unlike a timer of your own, it is still there after this session ends and after the Hub or the computer starts again. With \"script\", a program looks first whether there is anything to do, which costs no tokens. A worker can only schedule for itself, its lead and the other workers of its lead, with \"session\".",
            json!({
                "type": "object",
                "properties": fields(),
                "required": ["name", "task"],
            }),
        ),
        tool(
            UPDATE,
            "Change a schedule of Alweice Hub. Give only what is to change. \"cron\" takes the place of \"at\", and \"session\" that of \"folder\", and the other way round. \"script\": null takes the script away. When you give \"agent\" without \"model\", the schedule goes back to the model a new session of that agent gets. A paused schedule stays paused until you resume it with control_schedule.",
            json!({
                "type": "object",
                "properties": to_update,
                "required": ["schedule"],
            }),
        ),
        tool(
            DELETE,
            "Delete a schedule of Alweice Hub. To only stop it for a while, pause it with control_schedule.",
            json!({
                "type": "object",
                "properties": {"schedule": schedule.clone()},
                "required": ["schedule"],
            }),
        ),
        tool(
            CONTROL,
            "Run a schedule of Alweice Hub now, pause it, or resume it. \"run\" works while it is paused too, and does not change when it comes next.",
            json!({
                "type": "object",
                "properties": {
                    "schedule": schedule,
                    "action": {"type": "string", "enum": ["run", "pause", "resume"]},
                },
                "required": ["schedule", "action"],
            }),
        ),
        ScheduleTool {
            if_unanswered: NO_ANSWER,
            only_of_schedules: true,
            ..tool(
                REPORT,
                "Tell Alweice Hub how the scheduled work of this session ended. Call it once, as the last thing you do, when everything is done, also what your workers and background work do. The session is closed when your turn ends. When the user goes on with this session later, do not call it again.",
                json!({
                    "type": "object",
                    "properties": {
                        "result": {"type": "string", "enum": ["done", "nothing", "failed"], "description": "\"nothing\" when there was nothing to do"},
                        "summary": {"type": "string", "description": "One sentence: what came of it"},
                    },
                    "required": ["result", "summary"],
                }),
            )
        },
    ]
}

#[async_trait]
impl AgentTool for ScheduleTool {
    fn name(&self) -> &'static str {
        self.name
    }

    fn description(&self) -> &'static str {
        self.description
    }

    fn input_schema(&self) -> Value {
        self.input_schema.clone()
    }

    fn auto_allow(&self) -> bool {
        true
    }

    fn is_given(&self, ctx: &ToolContext) -> bool {
        ctx.opened_by_schedule || !self.only_of_schedules
    }

    fn prepare(&self, _ctx: &ToolContext) -> Result<ToolPrep, ToolError> {
        Ok(ToolPrep {
            extra_dirs: Vec::new(),
            guide: None,
        })
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> ToolOutcome {
        match self.messages.upgrade() {
            Some(messages) => {
                let asked = messages.call(&ctx.session, self.name, args, self.if_unanswered);
                asked.await
            }
            None => ToolOutcome::Err(SHUTTING_DOWN.to_string()),
        }
    }
}

pub(crate) struct ScheduleTools(pub Weak<Inner>);

#[async_trait]
impl OwnerTools for ScheduleTools {
    async fn call(&self, session: &str, tool: &str, args: &Value) -> Option<ToolOutcome> {
        if ![LIST, CREATE, UPDATE, DELETE, CONTROL, REPORT].contains(&tool) {
            return None;
        }
        let Some(inner) = self.0.upgrade() else {
            return Some(ToolOutcome::Err(SHUTTING_DOWN.to_string()));
        };
        let state = SchedulesState(inner);
        let done = match tool {
            LIST => state.list_for(session).await,
            CREATE => state.create_for(session, args).await,
            UPDATE => state.update_for(session, args).await,
            DELETE => state.delete_for(session, args).await,
            CONTROL => state.control_for(session, args).await,
            _ => state.report_for(session, args).await,
        };
        Some(match done {
            Ok(text) => ToolOutcome::Ok(text),
            Err(why) => ToolOutcome::Err(why),
        })
    }
}

#[derive(Serialize)]
struct List {
    schedules: Vec<ScheduleView>,
}

fn as_text(answer: &impl Serialize) -> String {
    serde_json::to_string(answer).unwrap_or_default()
}

async fn in_time<T>(
    asked: impl Future<Output = Result<T, String>>,
    if_late: &str,
) -> Result<T, String> {
    let asked = tokio::time::timeout(TOOL_WAIT, asked).await;
    asked.unwrap_or_else(|_| Err(if_late.to_string()))
}

impl SchedulesState {
    fn failed(&self, e: String) -> String {
        self.internal("schedule tools", e).message
    }

    async fn caller(&self, session: &str) -> Result<Caller, String> {
        Caller::find(&self.0.teams, session).await
    }

    async fn caller_and_schedule(
        &self,
        session: &str,
        args: &Value,
    ) -> Result<(Caller, Schedule), String> {
        let caller = self.caller(session).await?;
        let id = args["schedule"].as_str().unwrap_or_default();
        let schedule = self.get(id).await.map_err(|e| self.failed(e))?;
        let schedule = schedule.filter(|schedule| caller.may_change(&schedule.target));
        let schedule = schedule.ok_or(NO_SCHEDULE)?;
        Ok((caller, schedule))
    }

    fn answer(&self, changed: Result<Option<ScheduleView>, String>) -> Result<String, String> {
        let changed = changed.map_err(|e| self.failed(e))?;
        Ok(as_text(&changed.ok_or(NO_SCHEDULE)?))
    }

    async fn list_for(&self, session: &str) -> Result<String, String> {
        let listed = async {
            let caller = self.caller(session).await?;
            let listed = self.list_where(move |schedule| caller.may_change(&schedule.target));
            listed.await.map_err(|e| self.failed(e))
        };
        let (schedules, _) = in_time(listed, NO_ANSWER).await?;
        Ok(as_text(&List { schedules }))
    }

    async fn create_for(&self, session: &str, args: &Value) -> Result<String, String> {
        let prepared = async {
            let now = self.0.clock.now();
            let wish = Wish::read(args, now, &self.0.zone())?.whole()?;
            let caller = self.caller(session).await?;
            Ok(NewSchedule {
                target: caller.target(&self.0, wish.whom, None).await?,
                name: wish.name,
                task: wish.task,
                when: wish.when,
                script: wish.script,
                script_minutes: wish.script_minutes.unwrap_or(SCRIPT_MINUTES),
                counts_from: now,
            })
        };
        let new = in_time(prepared, MAY_BE_DONE).await?;
        self.answer(self.create(new).await.map(Some))
    }

    async fn update_for(&self, session: &str, args: &Value) -> Result<String, String> {
        let prepared = async {
            let now = self.0.clock.now();
            let (caller, schedule) = self.caller_and_schedule(session, args).await?;
            let wish = Wish::read(args, now, &self.0.zone())?;
            let target = match wish.whom {
                Some(whom) => {
                    let target = caller.target(&self.0, whom, Some(&schedule.target));
                    Some(target.await?)
                }
                None => None,
            };
            let edit = Edit {
                name: wish.name,
                task: wish.task,
                when: wish.when.map(|when| (when, now)),
                target,
                script: wish.script,
                script_minutes: wish.script_minutes,
            };
            Ok((schedule.id, edit))
        };
        let (id, edit) = in_time(prepared, MAY_BE_DONE).await?;
        self.answer(self.edit(&id, edit).await)
    }

    async fn delete_for(&self, session: &str, args: &Value) -> Result<String, String> {
        let found = self.caller_and_schedule(session, args);
        let (_, schedule) = in_time(found, MAY_BE_DONE).await?;
        match self.delete(&schedule.id).await {
            Ok(true) => Ok(DELETED.to_string()),
            Ok(false) => Err(NO_SCHEDULE.to_string()),
            Err(e) => Err(self.failed(e)),
        }
    }

    async fn control_for(&self, session: &str, args: &Value) -> Result<String, String> {
        let found = self.caller_and_schedule(session, args);
        let (_, schedule) = in_time(found, MAY_BE_DONE).await?;
        let button = match args["action"].as_str() {
            Some("run") => Button::Run,
            Some("pause") => Button::Pause,
            Some("resume") => Button::Resume,
            _ => return Err(BAD_ACTION.to_string()),
        };
        self.answer(self.press(&schedule.id, button).await)
    }

    async fn report_for(&self, session: &str, args: &Value) -> Result<String, String> {
        let caller = in_time(self.caller(session), NO_ANSWER).await?;
        self.take_report(caller.into_session(), args).await
    }
}
