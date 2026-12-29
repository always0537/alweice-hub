use super::*;

fn read(stream: &str, limit: usize) -> Found {
    answer_in(stream.as_bytes(), 7, limit).unwrap()
}

#[test]
fn an_answer_in_several_lines_is_put_together() {
    let stream = ": hi\r\nevent: message\r\ndata: {\"method\":\"x\",\"id\":7}\r\n\r\n\
                  data: {\"id\":6,\"result\":{}}\n\n\
                  data: {\"id\":7,\ndata:\"result\":{\"a\":1}}\n\ndata: never read";
    let Found::Answer(data) = read(stream, 1000) else {
        panic!("not found");
    };
    let answer: serde_json::Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(answer["result"]["a"], 1);
}

#[test]
fn a_stream_may_end_or_be_too_large() {
    assert!(matches!(
        read("data: {\"id\":6,\"result\":{}}\n\n", 1000),
        Found::End
    ));
    assert!(matches!(read("", 1000), Found::End));
    let endless = io::Read::chain(&b"data: "[..], io::repeat(b'a'));
    assert!(matches!(
        answer_in(endless, 7, 1000).unwrap(),
        Found::TooLarge
    ));
}

/// The last one may lack its empty line.
#[test]
fn an_answer_at_the_very_end_counts() {
    assert!(matches!(
        read("data: {\"id\":7,\"error\":{}}\n", 1000),
        Found::Answer(_)
    ));
}
