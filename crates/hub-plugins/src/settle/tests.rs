use crate::alone::Alone;
use crate::testing::SKILL;

#[tokio::test]
async fn a_try_again_installs_what_is_not_there() {
    let alone = Alone::start_with(&["claude", "agy"], |_| {}).await;
    alone.fake.have_one_per_name("agy");
    alone.put_in_store("01GONE", "jira", &[("skills/a/SKILL.md", SKILL)]);
    for (agent, has) in [("claude", Some(false)), ("agy", None)] {
        let again = alone.plugins.settle("jira".into(), agent.into());
        assert_eq!(alone.ended(again).await, None);
        assert_eq!(alone.fake.ours(agent, "jira"), has);
    }
    alone.plugins.shutdown().await;
}
