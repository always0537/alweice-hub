use hub_live::caller::Owner;
use serde_json::{Value, json};

use super::ScheduleName;
use crate::sessions::live::Opening;
use crate::sessions::tests::team::Rig;

#[tokio::test(start_paused = true)]
async fn a_session_knows_its_schedule() {
    let mut rig = Rig::new();
    let by_user = rig.create("hi").await;
    let schedule = ScheduleName {
        id: "01JSCHEDULE".to_string(),
        name: "Daily work".to_string(),
    };
    let opening = Opening {
        id: "01JOPENED".to_string(),
        agent_id: &rig.fx.ok.id,
        cwd: &rig.fx.work_str(),
        title: schedule.name.clone(),
        title_by_user: true,
        lead: None,
        schedule: Some(schedule),
        has_prompt: false,
    };
    let (view, _) = rig.sessions.open_new(opening, Owner::Here).await.unwrap();
    let named = json!({"id": "01JSCHEDULE", "name": "Daily work"});
    assert_eq!(json!(view)["schedule"], named);
    assert_eq!(rig.listed(&by_user).await["schedule"], Value::Null);

    rig.restart().await;
    assert_eq!(rig.listed(&view.id).await["schedule"], named);
    assert_eq!(rig.listed(&by_user).await["schedule"], Value::Null);
}
