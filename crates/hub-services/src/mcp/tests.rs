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

#[test]
fn answers_come_as_they_are() {
    let missing =
        "{\"error\":true,\"message\":\"Issue \\\"NOSUCH-999999\\\" not found\",\"statusCode\":404}";
    for (content, is_error) in [
        (json!([{ "type": "text", "text": "a\nb" }]), false),
        (
            json!([{ "type": "image", "data": "AAAA", "mimeType": "image/png" }]),
            false,
        ),
        (json!([{ "type": "text", "text": missing }]), true),
    ] {
        let result = json!({ "content": content, "isError": is_error });
        let answer = McpResult::read(result.clone()).unwrap();
        assert_eq!(serde_json::to_value(answer).unwrap(), result);
    }
    let result = json!({ "structuredContent": { "a": [1] } });
    let answer = McpResult::read(result).unwrap();
    let text = json!({ "type": "text", "text": "{\"a\":[1]}" });
    assert_eq!(answer.content, [text]);
}

#[test]
fn a_result_has_a_largest_size() {
    let empty = json!({ "content": [{ "type": "text", "text": "" }], "isError": false });
    let room = 921_600 - empty.to_string().len();
    let read = |length: usize| {
        let mut result = empty.clone();
        result["content"][0]["text"] = json!("a".repeat(length));
        McpResult::read(result).unwrap()
    };
    let fits = read(room);
    assert_eq!(serde_json::to_vec(&fits).unwrap().len(), 921_600);
    assert!(!fits.is_error);
    let too_large = read(room + 1);
    assert!(too_large.is_error);
    assert_eq!(too_large.content[0]["text"], "The answer is too large.");
}
