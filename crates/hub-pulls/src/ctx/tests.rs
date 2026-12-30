use serde_json::json;

use super::*;

fn result(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

fn refused(status: Option<u16>, said: &str) -> Result<Value, CallError> {
    let said = said.to_string();
    Err(CallError::Refused { status, said })
}

#[test]
fn the_data_of_an_answer() {
    let answer = json!({ "data": { "values": [1] } }).to_string();
    let data = data_of(&result(&answer, false));
    assert_eq!(data, Ok(json!({ "values": [1] })));
    for unreadable in ["done", "{}", ""] {
        let data = data_of(&result(unreadable, false));
        assert_eq!(data, Err(CallError::Unknown), "{unreadable:?}");
    }
    let no_text = json!({ "content": [], "isError": false });
    assert_eq!(data_of(&no_text), Err(CallError::Unknown));
}

#[test]
fn what_a_tool_refuses() {
    let missing = json!({ "error": true, "message": "Not\n Found\u{7}", "statusCode": 404 });
    assert_eq!(
        data_of(&result(&missing.to_string(), true)),
        refused(Some(404), "Not Found")
    );
    let too_large = "The answer is too large.";
    assert_eq!(data_of(&result(too_large, true)), refused(None, too_large));
    let long = "é".repeat(301);
    assert_eq!(
        data_of(&result(&long, true)),
        refused(None, &"é".repeat(300))
    );
}
