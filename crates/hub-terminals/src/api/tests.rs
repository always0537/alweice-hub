use super::*;
use crate::terminals::tests::{Hub, elsewhere};

fn read(body: Value) -> Result<Change, String> {
    let read = read_change(body.as_object().unwrap());
    read.map_err(|refused| {
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
        refused.message
    })
}

#[test]
fn what_is_read_of_a_change() {
    let longest = "字".repeat(200);
    for (sent, name) in [(" dev ", "dev"), (&longest, &longest)] {
        let change = read(json!({ "name": sent }));
        assert!(matches!(change, Ok(Change::Name(read)) if read == *name));
    }
    for pinned in [true, false] {
        let change = read(json!({ "pinned": pinned }));
        assert!(matches!(change, Ok(Change::Pinned(read)) if read == pinned));
    }
    for name in ["  ".to_string(), "字".repeat(201)] {
        let refused = read(json!({ "name": name })).err().unwrap();
        assert_eq!(refused, "A name must be 1 to 200 characters.");
    }
    for body in [
        json!({}),
        json!({ "name": "x", "pinned": true }),
        json!({ "pinned": "yes" }),
        json!({ "shell": "cmd" }),
    ] {
        let refused = read(body).err().unwrap();
        let message = "Send either \"name\" or \"pinned\", which must be true or false.";
        assert_eq!(refused, message);
    }
}

#[test]
fn another_hub_is_given_its_launch() {
    let hub = Hub::new();
    let header = |made: (TerminalView, Option<Launch>)| {
        let r = launched(StatusCode::CREATED, made);
        assert_eq!(r.status(), StatusCode::CREATED);
        let header = r.headers().get("x-alweice-launch");
        header.map(|value| value.to_str().unwrap().to_string())
    };
    assert_eq!(header(hub.create_as(&Caller::Here).unwrap()), None);
    let made = hub.create_as(&elsewhere(None)).unwrap();
    let launch = made.1.as_ref().unwrap().as_str();
    let expected = format!("{}:{launch}", made.0.id);
    assert_eq!(header(made), Some(expected));
}
