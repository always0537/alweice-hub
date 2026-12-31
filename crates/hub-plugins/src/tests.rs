use serde_json::json;

use super::*;
use crate::service::EVENT;

#[tokio::test]
async fn an_event_is_of_no_session() {
    let bus = Arc::new(Bus::new());
    let publish = publish_on(&bus);
    let mut events = bus.subscribe(0, None);
    assert_eq!(events.next().await.unwrap().kind, "hello");
    publish(EVENT, json!({ "done": true }));
    let event = events.next().await.unwrap();
    assert_eq!(event.kind, "plugins.changed");
    assert_eq!(event.session, None);
    assert_eq!(event.data, json!({ "done": true }));
}
