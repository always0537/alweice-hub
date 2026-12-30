use std::sync::Arc;

use crate::act::TeamSessions;
use crate::acting::Acting;

struct Inner {
    is_on: bool,
    acting: Acting,
}

#[derive(Clone)]
pub struct TeamsState(Arc<Inner>);

impl TeamsState {
    pub(crate) fn new(is_on: bool, acting: Acting) -> TeamsState {
        TeamsState(Arc::new(Inner { is_on, acting }))
    }

    pub fn is_on(&self) -> bool {
        self.0.is_on
    }

    pub fn acting(&self) -> &Acting {
        &self.0.acting
    }

    pub fn set_here(&self, here: Arc<dyn TeamSessions>) {
        self.0.acting.set_here(here);
    }
}
