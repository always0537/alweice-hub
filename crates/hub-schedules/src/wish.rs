use hub_teams::text_of;
use jiff::tz::TimeZone;
use serde::Deserialize;
use serde_json::Value;

use crate::times::When;

const MAX_NAME: usize = 200;

const CRON_OR_AT: &str = "Give \"cron\" or \"at\", not both.";
pub(crate) const SESSION_OR_FOLDER: &str = "Give \"session\" or \"folder\", not both.";
pub(crate) const GO_WITH_FOLDER: &str =
    "\"machine\", \"agent\" and \"model\" go with \"folder\", not with \"session\".";
const NO_NAME: &str = "\"name\" must say what to call the schedule.";
const LONG_NAME: &str = "\"name\" can be at most 200 characters.";
const NO_TASK: &str = "\"task\" must say what the agent is to do.";
const BAD_SCRIPT: &str = "\"script\" must be a list of strings: the program and its arguments.";
const BAD_MINUTES: &str = "\"scriptMinutes\" must be a whole number, 1 or more.";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub folder: Option<String>,
    pub machine: Option<String>,
    pub agent: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Whom {
    Session(String),
    Folder(Place),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wish {
    pub name: Option<String>,
    pub task: Option<String>,
    pub when: Option<When>,
    pub whom: Option<Whom>,
    pub script: Option<Option<Vec<String>>>,
    pub script_minutes: Option<u32>,
}

fn text_or(args: &Value, key: &str, if_blank: &str) -> Result<Option<String>, String> {
    match (text_of(args, key)?, &args[key]) {
        (None, Value::Null) => Ok(None),
        (None, _) => Err(if_blank.to_string()),
        (text, _) => Ok(text),
    }
}

fn name(args: &Value) -> Result<Option<String>, String> {
    let name = text_or(args, "name", NO_NAME)?;
    match name {
        Some(name) if name.chars().count() > MAX_NAME => Err(LONG_NAME.to_string()),
        name => Ok(name),
    }
}

fn when(args: &Value, now: i64, zone: &TimeZone) -> Result<Option<When>, String> {
    match (text_of(args, "cron")?, text_of(args, "at")?) {
        (Some(_), Some(_)) => Err(CRON_OR_AT.to_string()),
        (Some(cron), None) => When::cron(&cron, now, zone).map(Some),
        (None, Some(at)) => When::at(&at, now, zone).map(Some),
        (None, None) => Ok(None),
    }
}

fn whom(args: &Value) -> Result<Option<Whom>, String> {
    let session = text_of(args, "session")?;
    let place = Place {
        folder: text_of(args, "folder")?,
        machine: text_of(args, "machine")?,
        agent: text_of(args, "agent")?,
        model: text_of(args, "model")?,
    };
    let is_about_a_folder = place != Place::default();
    match session {
        Some(_) if place.folder.is_some() => Err(SESSION_OR_FOLDER.to_string()),
        Some(_) if is_about_a_folder => Err(GO_WITH_FOLDER.to_string()),
        Some(session) => Ok(Some(Whom::Session(session))),
        None => Ok(is_about_a_folder.then_some(Whom::Folder(place))),
    }
}

fn script(args: &Value) -> Result<Option<Option<Vec<String>>>, String> {
    let script = match args.get("script") {
        None => return Ok(None),
        Some(Value::Null) => return Ok(Some(None)),
        Some(script) => Vec::<String>::deserialize(script).map_err(|_| BAD_SCRIPT)?,
    };
    match script.first() {
        Some(program) if !program.trim().is_empty() => Ok(Some(Some(script))),
        _ => Err(BAD_SCRIPT.to_string()),
    }
}

fn script_minutes(args: &Value) -> Result<Option<u32>, String> {
    let minutes = &args["scriptMinutes"];
    if minutes.is_null() {
        return Ok(None);
    }
    let minutes = minutes.as_u64().and_then(|minutes| minutes.try_into().ok());
    let minutes = minutes.filter(|minutes: &u32| *minutes >= 1);
    minutes.map(Some).ok_or_else(|| BAD_MINUTES.to_string())
}

impl Wish {
    pub(crate) fn read(args: &Value, now: i64, zone: &TimeZone) -> Result<Wish, String> {
        Ok(Wish {
            name: name(args)?,
            task: text_or(args, "task", NO_TASK)?,
            when: when(args, now, zone)?,
            whom: whom(args)?,
            script: script(args)?,
            script_minutes: script_minutes(args)?,
        })
    }

    pub(crate) fn whole(self) -> Result<WholeWish, String> {
        Ok(WholeWish {
            name: self.name.ok_or(NO_NAME)?,
            task: self.task.ok_or(NO_TASK)?,
            when: self.when.ok_or(CRON_OR_AT)?,
            whom: self.whom.ok_or(SESSION_OR_FOLDER)?,
            script: self.script.flatten(),
            script_minutes: self.script_minutes,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WholeWish {
    pub name: String,
    pub task: String,
    pub when: When,
    pub whom: Whom,
    pub script: Option<Vec<String>>,
    pub script_minutes: Option<u32>,
}
