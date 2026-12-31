use super::*;

#[test]
fn an_agent_calls_each_tool_without_the_user_being_asked() {
    let tools = given(&Weak::new());
    assert!(tools.iter().all(|tool| tool.auto_allow()));
    let names: Vec<_> = tools.iter().map(|tool| tool.name()).collect();
    let all = [
        "list_agents",
        "create_worker",
        "stop_worker",
        "end_worker",
        "answer_worker",
        "ask_user",
    ];
    assert_eq!(names, all);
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
