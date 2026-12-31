use std::sync::Mutex;

use async_trait::async_trait;
use hub_live::still_working::StillWorking;
use tokio::sync::watch;

use crate::self_update::SessionsForUpdate;

pub fn working(id: &str) -> StillWorking {
    StillWorking {
        id: id.to_string(),
        title: format!("title of {id}"),
        agent: "Work".to_string(),
        needs_you: false,
        turn: true,
        background: 0,
    }
}

#[derive(Default)]
pub struct FakeSessions {
    working: Mutex<Vec<StillWorking>>,
    waiting: watch::Sender<Vec<StillWorking>>,
    asked: Mutex<usize>,
    went_on: Mutex<usize>,
}

impl FakeSessions {
    pub fn set_working(&self, ids: &[&str]) {
        *self.working.lock().unwrap() = ids.iter().map(|id| working(id)).collect();
    }

    pub fn stops(&self, id: &str) {
        self.waiting
            .send_modify(|waiting| waiting.retain(|one| one.id != id));
    }

    pub fn asked(&self) -> usize {
        *self.asked.lock().unwrap()
    }

    pub fn went_on(&self) -> usize {
        *self.went_on.lock().unwrap()
    }
}

#[async_trait]
impl SessionsForUpdate for FakeSessions {
    async fn ask_to_stop(&self) {
        *self.asked.lock().unwrap() += 1;
        let working = self.working.lock().unwrap().clone();
        self.waiting.send_replace(working);
    }

    fn waiting(&self) -> watch::Receiver<Vec<StillWorking>> {
        self.waiting.subscribe()
    }

    async fn go_on(&self) {
        *self.went_on.lock().unwrap() += 1;
        self.waiting.send_replace(Vec::new());
    }
}
