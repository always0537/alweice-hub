use super::*;

const ID: &str = "3b9e6c1d2a4f40b8a1c3e5f7091b2d4e";

#[test]
fn picture_shown_round_trips() {
    assert_eq!(SERVER_NAME, "alweice-hub");
    assert_eq!(RENDER_HTML, "render_html");
    assert_eq!(
        TEAM_TOOLS,
        [
            "list_agents",
            "create_worker",
            "stop_worker",
            "end_worker",
            "answer_worker",
            "ask_user"
        ]
    );
    assert_eq!(
        picture_shown(ID),
        "Shown in the conversation as picture 3b9e6c1d2a4f40b8a1c3e5f7091b2d4e."
    );
    assert_eq!(
        parse_picture_shown(
            "Shown in the conversation as picture 3b9e6c1d2a4f40b8a1c3e5f7091b2d4e."
        ),
        Some(ID)
    );
    for id in [
        ID,
        "00000000000000000000000000000000",
        "ffffffffffffffffffffffffffffffff",
        "0123456789abcdef0123456789abcdef",
        "fedcba9876543210fedcba9876543210",
    ] {
        assert_eq!(parse_picture_shown(&picture_shown(id)), Some(id), "{id}");
    }
}

#[test]
fn parse_picture_shown_refuses_other_text() {
    let refused = [
        // 31 and 33 characters
        "Shown in the conversation as picture 3b9e6c1d2a4f40b8a1c3e5f7091b2d4.".to_string(),
        "Shown in the conversation as picture 3b9e6c1d2a4f40b8a1c3e5f7091b2d4e0.".to_string(),
        // uppercase hexadecimal, a `g`
        "Shown in the conversation as picture 3B9E6C1D2A4F40B8A1C3E5F7091B2D4E.".to_string(),
        "Shown in the conversation as picture 3b9e6c1d2a4f40b8a1c3e5f7091b2d4g.".to_string(),
        // no full stop, whitespace or a line break after it, text before it
        format!("Shown in the conversation as picture {ID}"),
        format!("{} ", picture_shown(ID)),
        format!("{}\n", picture_shown(ID)),
        format!("Done. {}", picture_shown(ID)),
        format!(" {}", picture_shown(ID)),
        String::new(),
        "Shown in the conversation.".to_string(),
        "Pictures cannot load anything from outside: https://cdn.example/x.js. Use /picture-lib/... or put it inline.".to_string(),
        // a path in place of the id
        "Shown in the conversation as picture ../../../../etc/passwd/aaaaaaaaaaaa.".to_string(),
    ];
    for text in &refused {
        assert_eq!(parse_picture_shown(text), None, "{text:?}");
    }
}
