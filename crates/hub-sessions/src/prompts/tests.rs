use std::time::Duration;

use super::*;

fn place() -> Place {
    let record = Record {
        id: "a1".into(),
        kind: "codex".into(),
        dir: None,
        name: "work".into(),
    };
    let home = std::env::temp_dir();
    Place::of(record, &home, &Kinds::new(hub_agent::adapters::ALL)).unwrap()
}

#[tokio::test(start_paused = true)]
async fn a_file_that_takes_too_long_is_given_up() {
    let start = tokio::time::Instant::now();
    let looked = in_time(std::future::pending()).await.unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(5));
    let place = place();
    let prompt = serde_json::to_value(place.prompt(looked, Vec::new())).unwrap();
    assert_eq!(
        prompt,
        json!({
            "id": "a1",
            "name": "work",
            "path": shown(&place.path),
            "linkTo": null,
            "state": "unreadable",
            "error": "reading it took too long",
            "size": null,
            "mtime": null,
            "content": null,
            "hash": null,
            "maxBytes": null,
            "instead": shown(place.instead.as_deref().unwrap()),
            "overrides": false,
            "sharedWith": [],
        })
    );
}
