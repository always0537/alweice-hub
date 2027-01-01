use super::*;

fn option(id: &str, label: &str) -> RequestOption {
    RequestOption {
        id: id.into(),
        label: label.into(),
        role: None,
    }
}

fn request(kind: RequestKind, title: &str, texts: &[&str]) -> Request {
    let question = |(i, text): (usize, &&str)| Question {
        id: i.to_string(),
        text: text.to_string(),
        options: vec![option("a", "A"), option("b", "B"), option("blue", "Blue")],
        multi: true,
        own: true,
    };
    Request {
        request_id: "q1".into(),
        kind,
        title: title.into(),
        body: None,
        options: vec![option("allow", "Allow once")],
        questions: texts.iter().enumerate().map(question).collect(),
    }
}

#[test]
fn what_was_asked() {
    use RequestKind::{Permission, Plan, Question};
    let two_lines = "Pick one.\nIt can change later.";
    let cases: [(RequestKind, &str, &[&str], &str); 8] = [
        (
            Question,
            "AskUserQuestion",
            &["Which color?"],
            "Which color?",
        ),
        (
            Question,
            "AskUserQuestion",
            &["Which color?", "What size?"],
            "1. Which color?\n2. What size?",
        ),
        (Question, "Color", &[two_lines], two_lines),
        (Question, "Pick", &[], "Pick"),
        (Question, "Pick", &[""], "Pick"),
        (Question, "Pick", &["", "What size?"], "1. \n2. What size?"),
        (Permission, "Run ls", &[], "Run ls"),
        (Plan, "Plan", &[], "Plan"),
    ];
    for (kind, title, texts, want) in cases {
        let request = request(kind, title, texts);
        assert_eq!(request.asked(), want, "{kind:?} {title} {texts:?}");
    }
}

#[test]
fn what_was_answered() {
    let pick = |id: &str| Answer::Option {
        option_id: id.into(),
    };
    let answers = |picked: &[(&str, &[&str])], own: &[(&str, &str)]| Answer::Answers {
        answers: picked
            .iter()
            .map(|(q, ids)| (q.to_string(), ids.iter().map(|id| id.to_string()).collect()))
            .collect(),
        own: own
            .iter()
            .map(|(q, text)| (q.to_string(), text.to_string()))
            .collect(),
    };
    let permission = request(RequestKind::Permission, "Run ls", &[]);
    let one = request(RequestKind::Question, "Pick", &["Which color?"]);
    let two = request(
        RequestKind::Question,
        "Pick",
        &["Which color?", "What size?"],
    );
    for (request, answer, want) in [
        (&permission, pick("allow"), "Allow once"),
        (&permission, pick("gone"), "gone"),
        (&one, answers(&[("0", &["blue"])], &[]), "Blue"),
        (
            &one,
            answers(&[("0", &["a", "b"])], &[("0", "C")]),
            "A, B, C",
        ),
        (
            &two,
            answers(&[("0", &["blue"])], &[("1", "Extra large")]),
            "1. Blue\n2. Extra large",
        ),
    ] {
        assert_eq!(request.answer_label(&answer), want, "{answer:?}");
    }
}
