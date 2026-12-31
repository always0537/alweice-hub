use std::time::Duration;

use hub_base::testing::Resp;
use hub_folders::testing::link;

use super::*;
use crate::testing::alone::Alone;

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

fn claude(alone: &Alone, name: &str) -> (String, PathBuf) {
    let dir = alone.folder(name);
    let id = alone.add_agent("claude", Some(&dir), name).id;
    (id, dir.join("CLAUDE.md"))
}

async fn prompts(alone: &Alone) -> Vec<Value> {
    let answer = alone.ask("GET", PROMPTS_PATH, "").await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(answer.all("cache-control"), ["no-store"]);
    answer.json()["prompts"].as_array().unwrap().clone()
}

async fn prompt(alone: &Alone, id: &str) -> Value {
    let all = prompts(alone).await;
    all.iter().find(|p| p["id"] == id).unwrap().clone()
}

fn mtime(path: &FilePath) -> Value {
    json!(millis(fs::metadata(path).unwrap().modified()))
}

#[tokio::test]
async fn every_agent_of_a_known_kind_is_listed() {
    let alone = Alone::start().await;
    let zeta = alone.add_agent("codex", None, "zeta").id;
    let beta = alone.add_agent("agy", None, "Beta").id;
    let alpha = alone.add_agent("claude", None, "alpha").id;
    alone.add_agent_of_an_unknown_kind("middle");
    let all = prompts(&alone).await;
    let of = |key: &str| all.iter().map(|p| p[key].clone()).collect::<Vec<_>>();
    assert_eq!(of("id"), [alpha, beta, zeta]);
    assert_eq!(of("name"), ["alpha", "Beta", "zeta"]);
    assert_eq!(all[1]["maxBytes"], 24_000);
}

#[tokio::test]
async fn every_prompt_is_read_as_it_is() {
    let alone = Alone::start().await;
    let (full, full_path) = claude(&alone, "a-full");
    let (_, none_path) = claude(&alone, "b-none");
    let (empty, empty_path) = claude(&alone, "c-empty");
    let text = "\u{feff}# Rules\r\nuse 中文\nlast\r\n";
    fs::write(&full_path, text).unwrap();
    fs::write(&empty_path, "").unwrap();

    let all = prompts(&alone).await;
    assert_eq!(all.len(), 3);
    assert_eq!(
        all[0],
        json!({
            "id": full,
            "name": "a-full",
            "path": shown(&full_path),
            "linkTo": null,
            "state": "ok",
            "error": null,
            "size": text.len(),
            "mtime": mtime(&full_path),
            "content": text,
            "hash": hash(text.as_bytes()),
            "maxBytes": null,
            "instead": null,
            "overrides": null,
            "sharedWith": [],
        })
    );
    assert_eq!(all[1]["path"], json!(shown(&none_path)));
    assert_eq!(all[1]["state"], "ok");
    for key in ["error", "size", "mtime", "content", "hash"] {
        assert_eq!(all[1][key], json!(null), "{key}");
    }
    assert_eq!(all[2]["id"], json!(empty));
    assert_eq!(all[2]["content"], "");
    assert_eq!(all[2]["hash"], json!(hash(b"")));
    assert_eq!(all[2]["size"], 0);
    let log = alone.log();
    assert!(!log.contains("Rules"), "{log}");
}

async fn assert_unreadable(alone: &Alone, id: &str, path: &FilePath, error: &str) {
    let p = prompt(alone, id).await;
    assert_eq!(p["state"], "unreadable", "{p}");
    assert_eq!(p["error"], error);
    assert_eq!((&p["content"], &p["hash"]), (&json!(null), &json!(null)));
    assert_eq!(p["mtime"], mtime(path), "{p}");
    let meta = fs::metadata(path).unwrap();
    let size = (!meta.is_dir()).then_some(meta.len());
    assert_eq!(p["size"], json!(size), "{p}");
}

#[tokio::test]
async fn what_cannot_be_read_is_said_of_it_alone() {
    let alone = Alone::start().await;
    let (good, path) = claude(&alone, "good");
    fs::write(&path, "fine").unwrap();
    let too_large = vec![b'a'; MAX_PROMPT as usize + 1];
    let mut want = vec![];
    for (name, bytes, error) in [
        ("latin", b"caf\xe9".to_vec(), "it is not UTF-8 text"),
        ("binary", b"a\0b".to_vec(), "it is not a text file"),
        ("large", too_large, "it is larger than 512 KiB"),
    ] {
        let (id, path) = claude(&alone, name);
        fs::write(&path, bytes).unwrap();
        want.push((id, path, error));
    }
    let (dir, path) = claude(&alone, "dir");
    fs::create_dir(&path).unwrap();
    want.push((dir, path, "it is not a file"));
    for (id, path, error) in want {
        assert_unreadable(&alone, &id, &path, error).await;
    }
    assert_eq!(prompt(&alone, &good).await["content"], "fine");
}

#[cfg(unix)]
#[tokio::test]
async fn a_fifo_and_a_closed_file_cannot_be_read() {
    let alone = Alone::start().await;
    let (id, path) = claude(&alone, "fifo");
    let made = std::process::Command::new("mkfifo").arg(&path).status();
    assert!(made.unwrap().success());
    assert_unreadable(&alone, &id, &path, "it is not a file").await;

    let (id, path) = claude(&alone, "closed");
    fs::write(&path, "secret").unwrap();
    hub_platform::set_unix_mode(&path, 0o200).unwrap();
    if File::open(&path).is_ok() {
        eprintln!("skipped: this user can read every file");
        return;
    }
    assert_unreadable(&alone, &id, &path, "permission denied").await;
}

#[tokio::test]
async fn a_prompt_of_the_largest_size_is_read() {
    let alone = Alone::start().await;
    let (id, path) = claude(&alone, "work");
    fs::write(&path, vec![b'a'; MAX_PROMPT as usize]).unwrap();
    let p = prompt(&alone, &id).await;
    let size = json!(512 * 1024);
    assert_eq!((&p["state"], &p["size"]), (&json!("ok"), &size));
    assert_eq!(p["content"].as_str().unwrap().len(), 512 * 1024);
}

#[tokio::test]
async fn a_folder_that_is_not_there() {
    let alone = Alone::start().await;
    let (picked, path) = claude(&alone, "picked");
    fs::remove_dir(path.parent().unwrap()).unwrap();
    let default = alone.add_agent("claude", None, "default").id;
    let p = prompt(&alone, &picked).await;
    assert_eq!(p["state"], "folder_missing");
    assert_eq!(p["path"], json!(shown(&path)));
    for key in ["error", "size", "mtime", "content", "hash"] {
        assert_eq!(p[key], json!(null), "{key}");
    }
    let p = prompt(&alone, &default).await;
    assert_eq!((&p["state"], &p["content"]), (&json!("ok"), &json!(null)));
}

#[tokio::test]
async fn a_link_is_followed_and_told() {
    let alone = Alone::start().await;
    let shared = alone.folder("shared");
    let (plain, plain_path) = claude(&alone, "plain");
    fs::write(&plain_path, "plain").unwrap();
    assert_eq!(prompt(&alone, &plain).await["linkTo"], json!(null));

    let (file, file_path) = claude(&alone, "file");
    let target = shared.join("rules.md");
    fs::write(&target, "rules").unwrap();
    if !link(&target, &file_path) {
        return;
    }
    let p = prompt(&alone, &file).await;
    assert_eq!(p["linkTo"], json!(shown(&target)));
    assert_eq!(p["path"], json!(shown(&file_path)));
    assert_eq!(p["content"], "rules");

    let (dangling, dangling_path) = claude(&alone, "dangling");
    let gone = shared.join("gone.md");
    assert!(link(&gone, &dangling_path));
    let p = prompt(&alone, &dangling).await;
    assert_eq!(p["linkTo"], json!(shown(&gone)));
    assert_eq!((&p["state"], &p["content"]), (&json!("ok"), &json!(null)));

    let real = alone.folder("real");
    fs::write(real.join("CLAUDE.md"), "in a linked folder").unwrap();
    let at = shared.with_file_name("linked");
    assert!(link(&real, &at));
    let id = alone.add_agent("claude", Some(&at), "linked").id;
    let p = prompt(&alone, &id).await;
    assert_eq!(p["linkTo"], json!(shown(&real.join("CLAUDE.md"))));
    assert_eq!(p["path"], json!(shown(&at.join("CLAUDE.md"))));
    assert_eq!(p["content"], "in a linked folder");
}

#[tokio::test]
async fn agents_with_one_file_name_each_other() {
    let alone = Alone::start().await;
    let (first, path) = claude(&alone, "first");
    fs::write(&path, "both").unwrap();
    let (second, second_path) = claude(&alone, "second");
    let (third, third_path) = claude(&alone, "third");
    fs::write(&third_path, "both").unwrap();
    if !link(&path, &second_path) {
        return;
    }
    let shared = async |id: &str| prompt(&alone, id).await["sharedWith"].clone();
    assert_eq!(shared(&first).await, json!([second]));
    assert_eq!(shared(&second).await, json!([first]));
    assert_eq!(shared(&third).await, json!([]));
}

#[tokio::test]
async fn whether_codex_reads_another_file_instead() {
    let alone = Alone::start().await;
    let dir = alone.folder("codex-dir");
    let id = alone.add_agent("codex", Some(&dir), "codex").id;
    let instead = dir.join("AGENTS.override.md");
    for (text, overrides) in [
        (None, false),
        (Some(" \r\n\t\n"), false),
        (Some("\nuse this"), true),
    ] {
        if let Some(text) = text {
            fs::write(&instead, text).unwrap();
        }
        let p = prompt(&alone, &id).await;
        assert_eq!(p["path"], json!(shown(&dir.join("AGENTS.md"))));
        assert_eq!(p["instead"], json!(shown(&instead)));
        assert_eq!(p["overrides"], json!(overrides), "{text:?}");
    }
    for (kind, name) in [("claude", "c"), ("agy", "a")] {
        let id = alone.add_agent(kind, None, name).id;
        let p = prompt(&alone, &id).await;
        let both = (&p["instead"], &p["overrides"]);
        assert_eq!(both, (&json!(null), &json!(null)), "{kind}");
    }
}

#[tokio::test]
async fn only_a_browser_reads_the_prompts() {
    let alone = Alone::start().await;
    claude(&alone, "work");
    let get = async |auth: Option<Auth>, via: Option<&'static str>| {
        let mut headers = HeaderMap::new();
        if let Some(via) = via {
            headers.insert(hub_base::auth::VIA_HEADER, HeaderValue::from_static(via));
        }
        let state = State(alone.state.clone());
        read(state, auth.map(Extension), headers).await.status()
    };
    assert_eq!(get(None, None).await, StatusCode::FORBIDDEN);
    assert_eq!(get(Some(Auth::Bearer), None).await, StatusCode::FORBIDDEN);
    let through = get(Some(Auth::Bearer), Some("browser")).await;
    assert_eq!(through, StatusCode::OK);
}

async fn put(alone: &Alone, id: &str, base: Value, content: Value) -> Resp {
    let body = json!({"base": base, "content": content}).to_string();
    let path = PROMPT_PATH.replace("{id}", id);
    alone.ask("PUT", &path, body).await
}

async fn assert_written(
    alone: &Alone,
    answer: &Resp,
    id: &str,
    path: &FilePath,
    want: Option<&str>,
) {
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(answer.all("cache-control"), ["no-store"]);
    let there = fs::read(path).ok();
    assert_eq!(there.as_deref(), want.map(str::as_bytes));
    let written = answer.json()["prompt"].clone();
    assert_eq!(written["content"], json!(want));
    assert_eq!(written["hash"], json!(want.map(|w| hash(w.as_bytes()))));
    assert_eq!(written, prompt(alone, id).await);
}

fn assert_refused(answer: &Resp, status: u16, code: &str) {
    assert_eq!((answer.status, answer.code()), (status, code.to_string()));
}

#[tokio::test]
async fn a_prompt_that_is_not_there_is_made() {
    let alone = Alone::start().await;
    let (picked, path) = claude(&alone, "picked");
    let r = put(&alone, &picked, json!(null), json!("new")).await;
    assert_written(&alone, &r, &picked, &path, Some("new")).await;
    let default = alone.add_agent("codex", None, "default").id;
    let dir = alone.home().join(".codex");
    assert!(!dir.exists());
    let r = put(&alone, &default, json!(null), json!("")).await;
    let path = dir.join("AGENTS.md");
    assert_written(&alone, &r, &default, &path, Some("")).await;
    let r = put(&alone, &default, json!(null), json!("again")).await;
    assert_refused(&r, 409, "CHANGED");
    assert_eq!(fs::read(&path).unwrap(), b"");
}

#[tokio::test]
async fn a_prompt_is_deleted() {
    let alone = Alone::start().await;
    let (id, path) = claude(&alone, "work");
    fs::write(&path, "old").unwrap();
    let r = put(&alone, &id, json!(hash(b"old")), json!(null)).await;
    assert_written(&alone, &r, &id, &path, None).await;
    let left = fs::read_dir(path.parent().unwrap()).unwrap();
    assert_eq!(left.count(), 0);

    let target = alone.folder("shared").join("rules.md");
    fs::write(&target, "rules").unwrap();
    if !link(&target, &path) {
        return;
    }
    let r = put(&alone, &id, json!(hash(b"rules")), json!(null)).await;
    assert_written(&alone, &r, &id, &target, None).await;
    assert_eq!(r.json()["prompt"]["linkTo"], json!(shown(&target)));
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
}

#[tokio::test]
async fn a_linked_prompt_is_told_as_shared() {
    let alone = Alone::start().await;
    let (id, path) = claude(&alone, "work");
    let (other, other_path) = claude(&alone, "other");
    fs::write(&other_path, "old").unwrap();
    if !link(&other_path, &path) {
        return;
    }
    let r = put(&alone, &id, json!(hash(b"old")), json!("new")).await;
    assert_written(&alone, &r, &id, &other_path, Some("new")).await;
    assert_eq!(r.json()["prompt"]["sharedWith"], json!([other]));
    assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
}

#[tokio::test]
async fn a_picked_folder_is_never_made_again() {
    let alone = Alone::start().await;
    let (id, path) = claude(&alone, "work");
    fs::remove_dir(path.parent().unwrap()).unwrap();
    for (base, content) in [
        (json!(null), json!("new")),
        (json!(hash(b"old")), json!("new")),
        (json!(hash(b"old")), json!(null)),
    ] {
        let r = put(&alone, &id, base, content).await;
        assert_refused(&r, 409, "FOLDER_MISSING");
        let message = &r.json()["error"]["message"];
        assert_eq!(message, "this agent's folder is missing");
    }
    assert!(!path.parent().unwrap().exists());
}

#[tokio::test]
async fn a_large_prompt_is_written() {
    let alone = Alone::start().await;
    let (id, path) = claude(&alone, "work");
    let big = "a".repeat(200 * 1024);
    let r = put(&alone, &id, json!(null), json!(big)).await;
    assert_written(&alone, &r, &id, &path, Some(&big)).await;
}
