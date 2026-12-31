use crate::hosts::{ALL, GitHost};

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub hosts: Option<Vec<&'static dyn GitHost>>,
}

impl Hooks {
    pub(crate) fn hosts(&self) -> Vec<&'static dyn GitHost> {
        #[cfg(feature = "test-hooks")]
        if let Some(hosts) = &self.hosts {
            return hosts.clone();
        }
        ALL.to_vec()
    }
}
