use hub_teams::act::ActError;
use hub_teams::acting::Place;
use hub_teams::live::Seen;
use hub_teams::{Around, Machine, NOT_KNOWN, TeamsState, agent_id, offline, sees};

use crate::schedule::{InFolder, Target, Work};
use crate::state::Inner;
use crate::wish::{self, GO_WITH_FOLDER, SESSION_OR_FOLDER, Whom};

const ME: &str = "me";
const NO_SESSION: &str = "No such session in list_sessions.";
const OF_A_WORKER: &str =
    "A worker can only schedule for itself, its lead and the other workers of its lead.";

pub(crate) struct Caller {
    around: Around,
    me: Seen,
}

fn in_reach(machine: Machine) -> Result<Machine, String> {
    match machine.is_online {
        true => Ok(machine),
        false => Err(offline(&machine)),
    }
}

async fn agent_on(
    teams: &TeamsState,
    machine: &Machine,
    name: Option<&str>,
) -> Result<(String, String), String> {
    let known = teams.acting().agents(&machine.id).await;
    let known = known.map_err(|e: ActError| e.to_string())?;
    let id = agent_id(known.clone(), name, &machine.name)?;
    let agent = known.agents.into_iter().find(|agent| agent.id == id);
    let name = agent.map_or_else(|| id.clone(), |agent| agent.name);
    Ok((id, name))
}

impl Caller {
    pub(crate) async fn find(teams: &TeamsState, session: &str) -> Result<Caller, String> {
        let around = teams.around().await.map_err(|e| e.to_string())?;
        let me = around.find(session).cloned().ok_or(NOT_KNOWN)?;
        Ok(Caller { around, me })
    }

    pub(crate) fn into_session(self) -> Seen {
        self.me
    }

    fn is_worker(&self) -> bool {
        self.me.session.lead.is_some()
    }

    fn sees(&self, seen: &Seen) -> bool {
        sees(Some(&self.me.session), &seen.session)
    }

    pub(crate) fn may_change(&self, target: &Target) -> bool {
        if !self.is_worker() {
            return true;
        }
        let Work::Session(session) = &target.work else {
            return false;
        };
        let place = Place::new(&target.machine, session);
        let mut own = self.around.own.iter();
        own.any(|seen| seen.place == place && self.sees(seen))
    }

    pub(crate) async fn target(
        &self,
        of: &Inner,
        whom: Whom,
        before: Option<&Target>,
    ) -> Result<Target, String> {
        match whom {
            Whom::Session(session) => self.in_session(&of.teams, &session),
            Whom::Folder(place) => self.in_folder(of, place, before).await,
        }
    }

    fn in_session(&self, teams: &TeamsState, session: &str) -> Result<Target, String> {
        let session = match session.trim() {
            ME => &self.me.session.id,
            session => session,
        };
        let seen = self.around.find(session).filter(|seen| self.sees(seen));
        let not_seen = match self.is_worker() {
            true => OF_A_WORKER,
            false => NO_SESSION,
        };
        let place = seen.ok_or(not_seen)?.place.clone();
        let machine = in_reach(teams.machine(&place.machine)?)?;
        Ok(Target {
            machine: machine.id,
            machine_name: machine.name,
            work: Work::Session(place.session),
        })
    }

    async fn in_folder(
        &self,
        of: &Inner,
        wish: wish::Place,
        before: Option<&Target>,
    ) -> Result<Target, String> {
        let kept = match before.map(|target| (&target.machine, &target.work)) {
            Some((machine, Work::Folder(folder))) => Some((machine, folder)),
            Some((_, Work::Session(_))) if wish.folder.is_none() => {
                return Err(GO_WITH_FOLDER.to_string());
            }
            Some((_, Work::Session(_))) | None => None,
        };
        let folder = wish.folder.as_ref().or(kept.map(|(_, kept)| &kept.cwd));
        let folder = folder.ok_or(SESSION_OR_FOLDER)?;
        if self.is_worker() {
            return Err(OF_A_WORKER.to_string());
        }
        let machine = match (&wish.machine, kept) {
            (Some(name), _) => of.teams.machine_named(name)?,
            (None, Some((machine, _))) => of.teams.machine(machine)?,
            (None, None) => of.teams.machine(&self.me.place.machine)?,
        };
        let machine = in_reach(machine)?;
        let (agent_id, agent_name) = match (&wish.agent, kept) {
            (None, Some((on, kept))) if *on == machine.id => {
                (kept.agent_id.clone(), kept.agent_name.clone())
            }
            (name, kept) => {
                let name = name.as_ref().or(kept.map(|(_, kept)| &kept.agent_name));
                agent_on(&of.teams, &machine, name.map(String::as_str)).await?
            }
        };
        let cwd = of.check_folder(&machine, folder).await?;
        let kept_model = kept.filter(|_| wish.agent.is_none());
        let kept_model = kept_model.and_then(|(_, kept)| kept.model.clone());
        Ok(Target {
            machine: machine.id,
            machine_name: machine.name,
            work: Work::Folder(InFolder {
                cwd,
                agent_id,
                agent_name,
                model: wish.model.or(kept_model),
            }),
        })
    }
}
