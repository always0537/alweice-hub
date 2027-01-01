use std::time::Duration;

use hub_machines::machines::datalink::LOCAL;
use hub_machines::messages::Reached;
use tokio::time::timeout;

use crate::live::LiveSessions;
use crate::state::Inner;

#[cfg(test)]
mod tests;

const LIST_WAIT: Duration = Duration::from_secs(30);

impl Inner {
    pub(crate) async fn reach(&self, machine: &str, within: Option<Duration>) -> Reached {
        let reaching = self.reach_to_the_end(machine);
        match within {
            Some(within) => timeout(within, reaching)
                .await
                .unwrap_or(Reached::StillTrying),
            None => reaching.await,
        }
    }

    async fn reach_to_the_end(&self, machine: &str) -> Reached {
        if machine == LOCAL {
            return Reached::Up;
        }
        if !self.hubs.reach(machine).await {
            return Reached::Offline;
        }
        match timeout(LIST_WAIT, self.list_is_read(machine)).await {
            Ok(true) => Reached::Up,
            Ok(false) => Reached::Offline,
            Err(_) => Reached::StillTrying,
        }
    }

    async fn list_is_read(&self, machine: &str) -> bool {
        self.follower.caught_up().await;
        let is_settled = |live: &LiveSessions| live.is_whole(machine) || !live.is_online(machine);
        self.live.wait_until(is_settled).await;
        self.live.is_whole(machine)
    }
}
