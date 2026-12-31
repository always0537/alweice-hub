use serde_json::json;

use super::QUOTAS_PATH;
use crate::testing::alone::Alone;

#[tokio::test]
async fn the_list_comes_with_its_number() {
    let alone = Alone::start().await;
    let answer = alone.ask("GET", QUOTAS_PATH, "").await;
    assert_eq!(answer.status, 200, "{}", answer.text());
    let seq = alone.state.sessions.seq();
    assert_eq!(answer.json(), json!({"seq": seq, "quotas": []}));
}
