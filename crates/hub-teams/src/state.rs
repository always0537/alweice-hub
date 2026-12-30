#[derive(Clone)]
pub struct TeamsState {
    is_on: bool,
}

impl TeamsState {
    pub(crate) fn new(is_on: bool) -> TeamsState {
        TeamsState { is_on }
    }

    pub fn is_on(&self) -> bool {
        self.is_on
    }
}
