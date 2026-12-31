use super::*;

fn names(is_on: bool) -> Vec<&'static str> {
    let tools = given(is_on, &Weak::new());
    assert!(tools.iter().all(|tool| tool.auto_allow()));
    tools.iter().map(|tool| tool.name()).collect()
}

#[test]
fn the_tools_are_only_there_while_teams_are_on() {
    assert_eq!(names(false), Vec::<&str>::new());
    let all = [
        "list_agents",
        "create_worker",
        "stop_worker",
        "end_worker",
        "answer_worker",
        "ask_user",
    ];
    assert_eq!(names(true), all);
}

#[test]
fn each_tool_that_changes_something_says_it_may_have_been_done() {
    let tools = all(&Weak::new()).map(|tool| tool.if_unanswered);
    let starting = "It may still be starting. Check list_sessions before you try again.";
    let done = "It is not known whether that was done. Check list_sessions before you try again.";
    assert_eq!(
        tools,
        [
            NO_ANSWER,
            starting,
            done,
            done,
            MAY_BE_DECIDED,
            MAY_BE_DECIDED
        ]
    );
}
