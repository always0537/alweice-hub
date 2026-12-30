use super::*;

fn read(body: &Value) -> Result<Value, ApiError> {
    Answer::read(body.as_object().unwrap()).map(Answer::into_body)
}

#[test]
fn an_answer_is_read_as_it_was_written() {
    let mcp = json!({"content": [{"type": "text", "text": "t"}], "isError": true});
    for body in [
        json!({"ok": true, "text": "t"}),
        json!({"ok": false, "text": "t"}),
        json!({"ok": true, "text": "", "mcp": mcp}),
        json!({"ok": true, "text": "", "ask": true}),
        json!({"ok": true, "text": "", "go": true}),
    ] {
        assert_eq!(read(&body).unwrap(), body);
    }
    for mcp in [json!({"content": []}), json!({"isError": true}), json!("t")] {
        assert!(read(&json!({"ok": true, "text": "", "mcp": mcp})).is_err());
    }
}
