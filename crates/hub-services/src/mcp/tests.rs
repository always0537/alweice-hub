use super::*;

#[test]
fn an_answer_is_the_result_or_the_error_of_its_request() {
    let read = |message: Value| read(message.to_string().as_bytes(), 7);
    assert_eq!(
        read(json!({ "id": 7, "result": { "a": 1 } })),
        Some(Message::Result(json!({ "a": 1 })))
    );
    let error = |id: Value| json!({ "id": id, "error": { "code": -32602, "message": "No" } });
    for id in [json!(7), Value::Null] {
        assert_eq!(read(error(id)), Some(Message::Error("No".to_string())));
    }
    assert_eq!(
        read(json!({ "id": 7, "error": { "code": -32602 } })),
        Some(Message::Error("error -32602".to_string()))
    );
    for message in [
        error(json!(6)),
        json!({ "id": 6, "result": {} }),
        json!({ "id": 7, "result": "x" }),
        json!([]),
    ] {
        assert_eq!(read(message.clone()), None, "{message}");
    }
}

#[test]
fn a_result_needs_something_in_it() {
    assert_eq!(McpResult::read(json!({ "isError": false })), None);
    let empty = McpResult::read(json!({ "content": [] })).unwrap();
    assert!(empty.content.is_empty() && !empty.is_error);
}
