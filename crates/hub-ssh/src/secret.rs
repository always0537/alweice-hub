use std::fmt;

#[cfg(test)]
mod tests;

/// A password. It cannot be printed (`Debug` shows `Secret(***)`, there is no `Display`) or
/// cloned; only the child process that logs in with it sees it, through its environment.
pub struct Secret(String);

impl Secret {
    pub fn new(password: String) -> Secret {
        Secret(password)
    }

    #[allow(dead_code)]
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}
