use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hub_base::error::ApiError;
use serde::Serialize;
use serde_json::json;

use crate::acting::Place;
use crate::changes::TeamChanges;
use crate::check::Everyone;
use crate::live::Seen;
use crate::session::Member;

const TEAM_UNREACHABLE: &str = "TEAM_UNREACHABLE";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct PlaceOfHub {
    machine: Option<String>,
    id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct OutOfReach {
    session: PlaceOfHub,
    title: String,
    machine: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NotTaken {
    Refused(ApiError),
    OutOfReach(Vec<OutOfReach>),
}

impl From<ApiError> for NotTaken {
    fn from(e: ApiError) -> NotTaken {
        NotTaken::Refused(e)
    }
}

fn message(unreachable: &[OutOfReach]) -> String {
    let each = |member: &OutOfReach| format!("\"{}\" is on {}", member.title, member.machine);
    let each: Vec<String> = unreachable.iter().map(each).collect();
    let all = each.join(" and ");
    format!("Can't take over: {all}, which this Hub can't reach.")
}

impl IntoResponse for NotTaken {
    fn into_response(self) -> Response {
        match self {
            NotTaken::Refused(e) => e.into_response(),
            NotTaken::OutOfReach(unreachable) => {
                let error = json!({"code": TEAM_UNREACHABLE, "message": message(&unreachable)});
                let body = json!({"error": error, "unreachable": unreachable});
                (StatusCode::CONFLICT, Json(body)).into_response()
            }
        }
    }
}

pub(super) struct WholeTeam {
    pub lead: Seen,
    pub workers: Vec<Seen>,
}

enum Found {
    Seen(Box<Seen>),
    Away(OutOfReach),
    Gone,
}

impl TeamChanges {
    pub(super) fn its_team(&self, asked: &Seen) -> Result<Option<WholeTeam>, NotTaken> {
        let everyone = self.everyone();
        let lead = match &asked.session.lead {
            Some(named) => match self.look_for(&everyone, named)? {
                Found::Seen(lead) => Some(*lead),
                Found::Away(lead) => return Err(NotTaken::OutOfReach(vec![lead])),
                Found::Gone => None,
            },
            None => {
                let has_workers = everyone.workers_of(&asked.place).next().is_some();
                (asked.session.team.is_some() || has_workers).then(|| asked.clone())
            }
        };
        if let Some(away) = self.away(lead.as_ref().unwrap_or(asked))? {
            return Err(NotTaken::OutOfReach(vec![away]));
        }
        lead.map(|lead| self.whole_team(&everyone, asked, lead))
            .transpose()
    }

    fn whole_team(
        &self,
        everyone: &Everyone,
        asked: &Seen,
        lead: Seen,
    ) -> Result<WholeTeam, NotTaken> {
        let mut workers = Vec::new();
        let mut unreachable = Vec::new();
        for worker in everyone.workers_of(&lead.place) {
            match self.away(worker)? {
                None => workers.push(worker.clone()),
                Some(away) if worker.place == asked.place => unreachable.push(away),
                Some(_) => {}
            }
        }
        let team = lead.session.team.iter();
        for named in team.flat_map(|team| &team.elsewhere) {
            let is_listed = |away: &OutOfReach| away.session.id == named.session;
            if let Found::Away(away) = self.look_for(everyone, named)?
                && !unreachable.iter().any(is_listed)
            {
                unreachable.push(away);
            }
        }
        if unreachable.is_empty() {
            Ok(WholeTeam { lead, workers })
        } else {
            Err(NotTaken::OutOfReach(unreachable))
        }
    }

    fn look_for(&self, everyone: &Everyone, named: &Member) -> Result<Found, ApiError> {
        let machine = everyone.machine_of(&named.hub);
        let Some(machine) = machine.filter(|machine| self.live.is_online(machine)) else {
            return Ok(Found::Away(OutOfReach {
                session: PlaceOfHub {
                    machine: machine.map(str::to_string),
                    id: named.session.clone(),
                },
                title: named.title.clone(),
                machine: named.machine.clone(),
            }));
        };
        self.check_read(machine, &named.machine)?;
        let seen = self.live.get(&Place::new(machine, &named.session));
        Ok(seen.map_or(Found::Gone, |seen| Found::Seen(Box::new(seen))))
    }

    fn away(&self, seen: &Seen) -> Result<Option<OutOfReach>, ApiError> {
        let id = &seen.place.machine;
        let machines = self.hubs.machines();
        let machine = machines.iter().find(|machine| machine.id == *id);
        let name = machine.map_or(&self.own.machine, |machine| &machine.name);
        if seen.is_online {
            return self.check_read(id, name).map(|()| None);
        }
        Ok(Some(OutOfReach {
            session: PlaceOfHub {
                machine: Some(id.clone()),
                id: seen.place.session.clone(),
            },
            title: seen.session.title.clone(),
            machine: name.clone(),
        }))
    }
}
