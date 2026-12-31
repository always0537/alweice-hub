use super::*;

fn names(is_on: bool) -> Vec<&'static str> {
    let tools = given(is_on, &Weak::new());
    assert!(tools.iter().all(|tool| tool.auto_allow()));
    tools.iter().map(|tool| tool.name()).collect()
}

#[test]
fn the_tools_are_only_there_while_teams_are_on() {
    assert_eq!(names(false), Vec::<&str>::new());
    assert_eq!(names(true), ["list_agents", "create_worker"]);
}
