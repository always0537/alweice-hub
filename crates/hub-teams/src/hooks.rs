use crate::Waits;

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub waits: Option<Waits>,
}

impl Hooks {
    pub fn waits(&self) -> Waits {
        #[cfg(feature = "test-hooks")]
        if let Some(waits) = self.waits {
            return waits;
        }
        Waits::default()
    }
}
