use std::sync::Arc;

use super::{Push, notifier, payload};
use crate::machines::MachineRow;
use crate::self_update::UpdateResult;

pub(crate) type UpdateEnded = Arc<dyn Fn(&MachineRow, &UpdateResult) + Send + Sync>;

pub(crate) fn told_by(push: Arc<Push>) -> UpdateEnded {
    Arc::new(move |machine, result| {
        let (push, machine, result) = (push.clone(), machine.clone(), result.clone());
        tokio::spawn(async move { tell(&push, Some(&machine), &result).await });
    })
}

pub(crate) async fn tell(push: &Arc<Push>, machine: Option<&MachineRow>, result: &UpdateResult) {
    let machine = machine.map(|row| (row.id.as_str(), row.name.as_str()));
    if let Some(body) = payload::update_notice(machine, result) {
        let of_its_own = ulid::Ulid::new();
        let topic = payload::topic(&format!("hub-update-{of_its_own}"));
        notifier::send(push, body, topic).await;
    }
}
