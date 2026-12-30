use std::time::Duration;

const TIME_LIMIT: Duration = Duration::from_secs(10);

const OUTPUT_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct Hooks {
    #[cfg(feature = "test-hooks")]
    pub time_limit: Option<Duration>,
    #[cfg(feature = "test-hooks")]
    pub output_limit: Option<usize>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) time: Duration,
    pub(crate) output: usize,
}

impl Hooks {
    pub(crate) fn limits(&self) -> Limits {
        #[cfg_attr(not(feature = "test-hooks"), allow(unused_mut))]
        let mut limits = Limits {
            time: TIME_LIMIT,
            output: OUTPUT_LIMIT,
        };
        #[cfg(feature = "test-hooks")]
        {
            limits.time = self.time_limit.unwrap_or(limits.time);
            limits.output = self.output_limit.unwrap_or(limits.output);
        }
        limits
    }
}
