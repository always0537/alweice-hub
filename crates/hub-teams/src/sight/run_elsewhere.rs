use std::collections::HashSet;

use crate::live::Seen;
use crate::session::Session;

pub(crate) struct RunElsewhere(HashSet<String>);

impl RunElsewhere {
    pub(crate) fn among(all: &[Seen], own_hub: &str) -> RunElsewhere {
        let of_another = |seen: &&Seen| {
            let team = seen.session.team.as_ref();
            team.is_some_and(|team| team.hub != own_hub)
        };
        let leads = all.iter().filter(of_another);
        RunElsewhere(leads.map(|lead| lead.session.id.clone()).collect())
    }

    pub(crate) fn has(&self, session: &Session) -> bool {
        self.0.contains(session.led_by().unwrap_or(&session.id))
    }
}
