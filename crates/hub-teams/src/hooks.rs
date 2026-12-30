#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub teams: Option<bool>,
}

impl Hooks {
    pub fn teams(&self) -> bool {
        #[cfg(feature = "test-hooks")]
        if let Some(teams) = self.teams {
            return teams;
        }
        crate::TEAMS
    }
}
