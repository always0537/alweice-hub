use crate::Waits;

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub teams: Option<bool>,
    #[cfg(feature = "test-hooks")]
    pub waits: Option<Waits>,
}

impl Hooks {
    pub fn teams(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        if let Some(teams) = self.teams {
            return teams;
        }
        crate::TEAMS
    }

    pub fn waits(&self) -> Waits {
        #[cfg(feature = "test-hooks")]
        if let Some(waits) = self.waits {
            return waits;
        }
        Waits::default()
    }
}
