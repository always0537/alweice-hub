use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};

use super::RenderHtml;
use super::check::{Refused, first_external};
use crate::agent_mcp::{AgentTool, ToolContext, ToolOutcome};
use crate::store;
use hub_base::Db;
use hub_base::clock::ManualClock;

const NOW: i64 = 1_800_000_000;

const DESCRIPTION: &str = "Show an .html file as a picture in the Alweice Hub conversation. Write \
the file in your drafts folder (its path is in the Alweice Hub guide in your instructions), then \
call this with its path and a short title. The picture is saved when you call this; to change it, \
edit the file and call this again (the earlier picture stays as it was).

Where it shows: where you call this. Text you wrote before the call is above it, text after the call
is below. Write a one-line lead-in first, call this, then explain the picture.

The design is up to you. The page runs its scripts, may load scripts, styles, fonts, images and
<iframe> pages from any CDN or site over https://, and may get data with fetch or a wss:// WebSocket.

Rules (files that break the first two are refused with the reason):
- One .html file, at most 1 MB.
- What it loads has a full https:// address or is inline (data: URLs): no http://, //host or relative
  URLs in src, href of <link> or SVG <image>/<use>, url() or @import. For another page use <iframe>,
  not <object> or <embed>.
- Put scripts at the end of <body>, or load them with defer and start your own code on
  DOMContentLoaded: when a CDN is slow, the rest of the picture then shows first.
- Never put passwords, tokens or other secrets in a picture: the code it loads can read them and send
  them away.
- localStorage and cookies are not available; reading them throws an exception. The picture cannot
  reach Alweice Hub, links do not open, forms are not sent, and clicks cannot reply to you.
- Height follows the content: never size anything with vh or 100%-of-viewport heights.
- Set your own background and text colours on <body>; the conversation may use a dark or a light
  theme.

Two libraries that work well:
- Mermaid: <script src=\"https://cdn.jsdelivr.net/npm/mermaid@11/dist/mermaid.min.js\"></script> (global
  `mermaid`; call mermaid.initialize({startOnLoad: true, flowchart: {useMaxWidth: false}, sequence:
  {useMaxWidth: false}, state: {useMaxWidth: false}, class: {useMaxWidth: false}, er: {useMaxWidth:
  false}, gantt: {useMaxWidth: false}})). Without useMaxWidth: false it shrinks a diagram to the width
  it is given, which makes its text unreadable on a phone. Also add .mermaid svg{max-width:none
  !important} to your CSS, put the diagram in <div style=\"overflow-x:auto\">, and never put it in a flex
  row.
- Chart.js: <script src=\"https://cdn.jsdelivr.net/npm/chart.js@4/dist/chart.umd.min.js\"></script>
  (global `Chart`).

Suggestion: the user often reads on a phone, where the picture is about 330 px wide (about 732 px on a
desktop), so make it easy to read there too. Fluid widths, text of at least 14 px, things stacked
instead of side by side and narrow top-down diagrams usually do it. Include <meta name=\"viewport\"
content=\"width=device-width, initial-scale=1\">.";

const GUIDE: &str = "## Drawing pictures (render_html)

The conversation view can show HTML pictures. When the user is weighing options, or an explanation
involves structure, flow or relations (architecture, data flow, sequences, states, UI layouts,
comparisons), draw a picture in addition to your text answer. Do not ask first; a picture is cheap.

Your drafts folder is {drafts}: write the picture's .html file there (not in the working folder),
then call render_html with its path. The rules the file must follow are in render_html's
description.";

const PLACES: [&str; 13] = [
    r#"<script src="{url}"></script>"#,
    r#"<img src="{url}">"#,
    r#"<img srcset="{url} 1x, data:image/png;base64,AA 2x">"#,
    r#"<img srcset="data:image/png;base64,AA 1x, {url} 2x">"#,
    r#"<video poster="{url}"></video>"#,
    r#"<link rel="stylesheet" href="{url}">"#,
    r#"<svg><image href="{url}"/></svg>"#,
    r#"<svg><use xlink:href="{url}"/></svg>"#,
    r#"<iframe src="{url}"></iframe>"#,
    "<style>a{background:url({url})}</style>",
    r#"<div style="background:url('{url}')"></div>"#,
    r#"<style>@import "{url}";</style>"#,
    "<style>@import url({url});</style>",
];

fn address(url: &str) -> Option<Refused> {
    Some(Refused::Address(url.to_string()))
}

#[test]
fn external_resources_are_found() {
    let cases = [
        (
            r#"<script src="http://cdn.example/x.js"></script>"#,
            "http://cdn.example/x.js",
        ),
        ("<img src=http://y/b.png>", "http://y/b.png"),
        (r#"<img srcset="a.png 1x, http://z/c.png 2x">"#, "a.png"),
        (
            r#"<img srcset="data:image/png;base64,AA 1x, http://z/c.png 2x">"#,
            "http://z/c.png",
        ),
        (
            r#"<img srcset="https://z/a.png 1x, http://z/d.png 2x">"#,
            "http://z/d.png",
        ),
        (
            r#"<video poster="http://p/q.png"></video>"#,
            "http://p/q.png",
        ),
        (
            r#"<link rel="stylesheet" href="http://s/x.css">"#,
            "http://s/x.css",
        ),
        (r#"<link rel="icon" href="x.ico">"#, "x.ico"),
        (r#"<svg><image href="http://i/x"/></svg>"#, "http://i/x"),
        (
            r#"<svg><use xlink:href="http://u/x#a"/></svg>"#,
            "http://u/x#a",
        ),
        (r#"<svg><feImage href="http://f/x"/></svg>"#, "http://f/x"),
        (
            r#"<style>@import url("http://w/d.css")</style>"#,
            "http://w/d.css",
        ),
        ("<style>@import 'http://w/e.css';</style>", "http://w/e.css"),
        (
            "<style>@import/* c */\"http://w/f.css\";</style>",
            "http://w/f.css",
        ),
        ("<style>a{background:url(http://v/x)}</style>", "http://v/x"),
        (
            r"<style>a{background:u\72l(http://v/y)}</style>",
            "http://v/y",
        ),
        (
            r#"<div style="background:url(&quot;http://s/e&quot;)"></div>"#,
            "http://s/e",
        ),
        (r#"<img src="&#104;ttp://x/a.png">"#, "http://x/a.png"),
        (r#"<img src="&#x68;ttp://x/b.png">"#, "http://x/b.png"),
        (
            r#"<iframe src="//evil.example/x"></iframe>"#,
            "//evil.example/x",
        ),
        (r#"<audio src="a.mp3"></audio>"#, "a.mp3"),
        (
            r#"<video><source src="http://m/x.mp4"></video>"#,
            "http://m/x.mp4",
        ),
        (r#"<video><track src="t.vtt"></video>"#, "t.vtt"),
        (
            "<style>@font-face{src:url(http://f/x.woff2)}</style>",
            "http://f/x.woff2",
        ),
        (
            r#"<style>a{background:url("http://a/b(1).png")}</style>"#,
            "http://a/b(1).png",
        ),
        (r#"<img src="&nbsp;data:x">"#, "&nbsp;data:x"),
        (
            r#"<img src="http://one/a.png"><img src="http://two/b.png">"#,
            "http://one/a.png",
        ),
        (
            r#"<style>a{background:url(http://one/a)}</style><img src="http://two/b">"#,
            "http://one/a",
        ),
        (
            r#"<img src="https://one/a.png"><img src="b.png"><img src="http://two/c.png">"#,
            "b.png",
        ),
    ];
    for (html, url) in cases {
        assert_eq!(first_external(html), address(url), "{html}");
    }
    for place in PLACES {
        for url in [
            "http://host/x",
            "//host/x",
            "a.png",
            "/x.js",
            "ftp://host/x",
        ] {
            let html = place.replace("{url}", url);
            assert_eq!(first_external(&html), address(url), "{html}");
        }
    }
    let long = format!(
        "<style>{}a{{background:url(http://v/long)}}</style>",
        "b{color:red}".repeat(2000)
    );
    assert_eq!(first_external(&long), address("http://v/long"));
    let ambiguous = r#"<select><xmp>x</xmp></select><img src="http://x/y.png">"#;
    assert_eq!(super::check::scan(ambiguous, true), (None, false));
    assert_eq!(first_external(ambiguous), address("http://x/y.png"));
}

#[test]
fn https_and_inline_resources_pass() {
    let cases = [
        r#"<script src="/picture-lib/mermaid@11/mermaid.min.js"></script>"#,
        r#"<script src="/picture-lib/chart.js@4/chart.umd.min.js"></script>"#,
        r#"<img src="data:image/png;base64,iVBORw0KGgo=">"#,
        r#"<img srcset="data:image/png;base64,AAAA 1x, data:image/png;base64,BBBB 2x">"#,
        r#"<img src="blob:x">"#,
        r##"<svg><use href="#a"/></svg>"##,
        r#"<a href="https://example.com">x</a>"#,
        "<style>a{background:url(data:image/svg+xml,%3Csvg%3E)}</style>",
        r##"<style>a{background:url("#g")}</style>"##,
        "<style>a{background:url(\"data:image/svg+xml;utf8,<svg><circle fill='rgb(255,0,0)'/></svg>\")}</style>",
        r#"<div style="background:url( 'data:image/svg+xml,<g transform=&quot;rotate(9)&quot;/>' )"></div>"#,
        r#"<div style="background:url(&quot;data:image/png;base64,AA&quot;)"></div>"#,
        r#"<img src=" DATA:image/png;base64,AA ">"#,
        "<!DOCTYPE html><html><head><title>x</title></head><body><h1>Hi</h1></body></html>",
        "<script>new WebSocket('wss://live/x'); document.body.append('http://not/loaded')</script>\
         <style>body{color:red}</style><p>x</p>",
        r#"<img src="&#104;ttps://x/a.png">"#,
        r#"<img src="&#x68;ttps&#58;//x/b.png">"#,
        r"<style>a{background:u\72l(https://v/y)}</style>",
        r#"<div style="background:url(&quot;https://s/e&quot;)"></div>"#,
    ];
    for html in cases {
        assert_eq!(first_external(html), None, "{html}");
    }
    for place in PLACES {
        for url in ["https://host/x", "HTTPS://Host/x", " https://host/x "] {
            let html = place.replace("{url}", url);
            assert_eq!(first_external(&html), None, "{html}");
        }
    }
}

#[test]
fn an_object_with_an_outside_address_is_refused() {
    for place in [
        r#"<object data="{url}"></object>"#,
        r#"<OBJECT DATA="{url}"></OBJECT>"#,
        r#"<embed src="{url}">"#,
    ] {
        for url in ["https://o/x", "http://o/x", "//o/x", "x.swf"] {
            let html = place.replace("{url}", url);
            let refused = Some(Refused::Embedded(url.to_string()));
            assert_eq!(first_external(&html), refused, "{html}");
        }
        let inline = place.replace("{url}", "data:image/svg+xml,%3Csvg%3E");
        assert_eq!(first_external(&inline), None, "{inline}");
    }
}

struct Env {
    tmp: tempfile::TempDir,
    db: Db,
    clock: Arc<ManualClock>,
    tool: RenderHtml,
    ctx: ToolContext,
}

impl Env {
    fn new() -> Env {
        Env::with_save_fail(false)
    }

    fn with_save_fail(save_fail: bool) -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let work = tmp.path().join("work");
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&work).unwrap();
        let db = Db::new(store::open(&data).unwrap());
        let clock = Arc::new(ManualClock::new(NOW));
        let tool = RenderHtml::new(db.clone(), clock.clone(), save_fail);
        let ctx = ToolContext {
            session: "S1".to_string(),
            cwd: work,
            data_dir: data,
            opened_by_schedule: false,
        };
        Env {
            tmp,
            db,
            clock,
            tool,
            ctx,
        }
    }

    fn drafts(&self) -> PathBuf {
        self.ctx.data_dir.join("drafts").join("S1")
    }

    fn work(&self) -> PathBuf {
        self.ctx.cwd.clone()
    }

    async fn call(&self, args: Value) -> ToolOutcome {
        self.tool.call(&self.ctx, args).await
    }

    async fn show(&self, path: &Path) -> ToolOutcome {
        self.call(json!({"path": path.to_str().unwrap()})).await
    }

    async fn rows(&self) -> Vec<Row> {
        self.db
            .call(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, session, title, path, html, created_at FROM pictures
                     ORDER BY rowid",
                )?;
                stmt.query_map([], |r| {
                    Ok(Row {
                        id: r.get(0)?,
                        session: r.get(1)?,
                        title: r.get(2)?,
                        path: r.get(3)?,
                        html: r.get(4)?,
                        created_at: r.get(5)?,
                    })
                })?
                .collect()
            })
            .await
            .unwrap()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    id: String,
    session: String,
    title: Option<String>,
    path: String,
    html: Vec<u8>,
    created_at: i64,
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn shown_id(outcome: &ToolOutcome) -> String {
    let ToolOutcome::Ok(text) = outcome else {
        panic!("{outcome:?}");
    };
    let id = text
        .strip_prefix("Shown in the conversation as picture ")
        .and_then(|t| t.strip_suffix('.'))
        .unwrap_or_else(|| panic!("{text}"));
    assert_eq!(id.len(), 32, "{text}");
    assert!(
        id.chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "{text}"
    );
    id.to_string()
}

#[cfg(unix)]
fn symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn symlink_dir(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}

#[cfg(unix)]
fn symlink_file(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn symlink_file(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

#[test]
fn prepare_makes_and_cleans_the_drafts_folder() {
    let env = Env::new();
    let drafts = env.drafts();
    assert!(!drafts.exists());

    let prep = env.tool.prepare(&env.ctx).unwrap();
    assert!(drafts.is_dir());
    assert_eq!(prep.extra_dirs, vec![drafts.clone()]);
    assert_eq!(
        prep.guide,
        Some(GUIDE.replace("{drafts}", &drafts.display().to_string()))
    );
    assert_eq!(env.tool.description(), DESCRIPTION);
    assert!(drafts.is_absolute());

    let kept = ["flow.html", "sub/a.html", "sub/AGENTS.md", "notes.txt"];
    for f in kept {
        write(&drafts.join(f), "x");
    }
    let deleted_files = [
        "AGENTS.md",
        "GEMINI.md",
        "CLAUDE.md",
        "CLAUDE.local.md",
        "x.md",
        "README.MD",
        ".claude/settings.json",
        ".mcp.json",
        ".hidden.html",
    ];
    for f in deleted_files {
        write(&drafts.join(f), "x");
    }
    fs::create_dir_all(drafts.join(".agents")).unwrap();
    fs::create_dir_all(drafts.join(".gemini")).unwrap();
    let outside = env.tmp.path().join("outside");
    write(&outside.join("keep.txt"), "x");
    let linked = symlink_dir(&outside, &drafts.join(".link"));

    let again = env.tool.prepare(&env.ctx).unwrap();
    assert_eq!(again, prep);
    for f in kept {
        assert!(drafts.join(f).is_file(), "{f}");
    }
    for f in deleted_files {
        assert!(!drafts.join(f).exists(), "{f}");
    }
    for d in [".claude", ".agents", ".gemini"] {
        assert!(!drafts.join(d).exists(), "{d}");
    }
    if linked {
        assert!(fs::symlink_metadata(drafts.join(".link")).is_err());
        assert!(outside.join("keep.txt").is_file());
    }
}

#[tokio::test]
async fn render_html_saves_a_copy() {
    let env = Env::new();
    env.tool.prepare(&env.ctx).unwrap();
    let flow = env.drafts().join("flow.html");
    write(&flow, "<h1>Hi</h1>");
    let path = flow.to_str().unwrap().to_string();

    let outcome = env
        .call(json!({"path": path, "title": "Pinia vs composable"}))
        .await;
    let id = shown_id(&outcome);
    let first = Row {
        id: id.clone(),
        session: "S1".to_string(),
        title: Some("Pinia vs composable".to_string()),
        path: path.clone(),
        html: b"<h1>Hi</h1>".to_vec(),
        created_at: NOW * 1000,
    };
    assert_eq!(env.rows().await, vec![first.clone()]);

    env.clock.advance(5);
    let id2 = shown_id(&env.call(json!({"path": path})).await);
    assert_ne!(id2, id);
    write(&flow, "<h1>Bye</h1>");
    let id3 = shown_id(&env.call(json!({"path": path})).await);
    let rows = env.rows().await;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0], first);
    assert_eq!(rows[1].id, id2);
    assert_eq!(rows[1].html, b"<h1>Hi</h1>");
    assert_eq!(rows[1].created_at, (NOW + 5) * 1000);
    assert_eq!(rows[2].id, id3);
    assert_eq!(rows[2].html, b"<h1>Bye</h1>");

    write(&env.work().join("w.html"), "<p>w</p>");
    shown_id(&env.show(&env.work().join("w.html")).await);
    write(&env.work().join("sub/flow.html"), "<p>s</p>");
    shown_id(&env.call(json!({"path": "sub/flow.html"})).await);
    assert_eq!(env.rows().await.last().unwrap().path, "sub/flow.html");
    write(&env.drafts().join("UP.HTM"), "<p>u</p>");
    shown_id(&env.show(&env.drafts().join("UP.HTM")).await);
    assert_eq!(env.rows().await.len(), 6);

    for (title, saved) in [
        (None, None),
        (Some("".to_string()), None),
        (Some("é".repeat(250)), Some("é".repeat(200))),
        (Some("t".repeat(200)), Some("t".repeat(200))),
    ] {
        let mut args = json!({"path": path});
        if let Some(t) = title {
            args["title"] = json!(t);
        }
        shown_id(&env.call(args).await);
        assert_eq!(env.rows().await.last().unwrap().title, saved);
    }
}

#[tokio::test]
async fn render_html_refuses_bad_files() {
    let env = Env::new();
    env.tool.prepare(&env.ctx).unwrap();
    let drafts = env.drafts();
    let drafts_shown = drafts.display().to_string();
    let p = |f: &Path| f.to_str().unwrap().to_string();

    let mut cases: Vec<(Value, String)> = vec![
        (json!({}), "render_html needs a path.".into()),
        (json!({"path": 3}), "render_html needs a path.".into()),
        (json!({"path": ""}), "render_html needs a path.".into()),
    ];

    let missing = p(&drafts.join("missing.html"));
    cases.push((
        json!({"path": missing}),
        format!("File not found: {missing}"),
    ));
    let folder = drafts.join("folder.html");
    fs::create_dir_all(&folder).unwrap();
    let folder = p(&folder);
    cases.push((json!({"path": folder}), format!("File not found: {folder}")));

    let above = env.tmp.path().join("x.html");
    write(&above, "<p>x</p>");
    let outside = |path: &str| {
        format!("Only .html files in the working folder or in {drafts_shown} are accepted: {path}")
    };
    cases.push((json!({"path": p(&above)}), outside(&p(&above))));
    cases.push((json!({"path": "../x.html"}), outside("../x.html")));
    if symlink_file(&above, &drafts.join("link.html")) {
        let link = p(&drafts.join("link.html"));
        cases.push((json!({"path": link}), outside(&link)));
    }

    let notes = drafts.join("notes.txt");
    write(&notes, "<p>x</p>");
    let notes = p(&notes);
    cases.push((
        json!({"path": notes}),
        format!("Not an .html file: {notes}"),
    ));

    let empty = drafts.join("empty.html");
    write(&empty, "");
    let empty = p(&empty);
    cases.push((
        json!({"path": empty}),
        format!("The file is empty: {empty}"),
    ));

    let big = drafts.join("big.html");
    write(&big, vec![b'a'; 1_048_577]);
    let big = p(&big);
    cases.push((
        json!({"path": big}),
        format!("{big} is 1048577 bytes; the limit is 1 MB."),
    ));

    let binary = drafts.join("binary.html");
    write(&binary, b"<p>\xFF</p>");
    let binary = p(&binary);
    cases.push((
        json!({"path": binary}),
        format!("The file is not UTF-8 text: {binary}"),
    ));

    let cdn = drafts.join("cdn.html");
    write(&cdn, r#"<script src="http://cdn.example/x.js"></script>"#);
    cases.push((
        json!({"path": p(&cdn)}),
        "Pictures can only load https:// and data: URLs: http://cdn.example/x.js. \
         Use the full https:// address, or put it inline."
            .into(),
    ));

    let embed = drafts.join("embed.html");
    write(&embed, r#"<embed src="https://cdn.example/x.pdf">"#);
    cases.push((
        json!({"path": p(&embed)}),
        "Pictures cannot use <object> or <embed> with an outside address: \
         https://cdn.example/x.pdf. Use <iframe> or <img>."
            .into(),
    ));

    for (args, message) in cases {
        assert_eq!(
            env.call(args.clone()).await,
            ToolOutcome::Err(message),
            "{args}"
        );
    }
    assert!(env.rows().await.is_empty());

    let max = drafts.join("max.html");
    write(&max, vec![b'a'; 1_048_576]);
    shown_id(&env.show(&max).await);
}

#[tokio::test]
async fn a_failed_save_is_an_error() {
    let env = Env::with_save_fail(true);
    env.tool.prepare(&env.ctx).unwrap();
    let flow = env.drafts().join("flow.html");
    write(&flow, "<h1>Hi</h1>");
    let ToolOutcome::Err(message) = env.show(&flow).await else {
        panic!("saved");
    };
    assert!(
        message.starts_with("Alweice Hub could not save the picture: "),
        "{message}"
    );
    assert!(env.rows().await.is_empty());
}

const DAY: i64 = 86_400;

async fn insert(db: &Db, id: &str, created_at: i64) {
    let id = id.to_string();
    db.call(move |conn| {
        conn.execute(
            "INSERT INTO pictures (id, session, title, path, html, created_at)
             VALUES (?1, 'S1', NULL, 'p.html', X'00', ?2)",
            rusqlite::params![id, created_at],
        )
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cleanup_drops_old_pictures() {
    let env = Env::new();
    insert(&env.db, "old", (NOW - 31 * DAY) * 1000).await;
    insert(&env.db, "edge", (NOW - 30 * DAY) * 1000).await;
    insert(&env.db, "new", (NOW - DAY) * 1000).await;
    super::cleanup_once(&env.db, &*env.clock, &env.ctx.data_dir, &Default::default())
        .await
        .unwrap();
    let ids: Vec<String> = env.rows().await.into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["edge", "new"]);
}

fn set_mtime(path: &Path, secs: i64) {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs as u64);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

#[tokio::test]
async fn cleanup_drops_old_drafts() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let db = Db::new(store::open(&data).unwrap());
    // Folders cannot be given a time: the clock is 31 days ahead instead.
    let real_now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let clock = ManualClock::new(real_now + 31 * DAY);
    let now = hub_base::clock::Clock::now(&clock);
    let old = now - 31 * DAY;
    let recent = now - DAY;
    let drafts = data.join("drafts");
    let file = |rel: &str, mtime: i64| {
        let p = drafts.join(rel);
        write(&p, "x");
        set_mtime(&p, mtime);
        p
    };
    let a_old = file("A/old.html", old);
    let a_new = file("A/new.html", recent);
    let a_old2 = file("A/sub/old2.html", old);
    file("B/old.html", old);
    let c_old = file("C/old.html", old);
    let outside = tmp.path().join("outside");
    write(&outside.join("keep.txt"), "x");
    let linked = symlink_dir(&outside, &drafts.join("A").join("link"));

    let mcp = crate::agent_mcp::AgentMcp::new(
        data.clone(),
        7801,
        "0".to_string(),
        hub_base::log::Log::new(&data),
        Vec::new(),
    );
    let _c = mcp
        .prepare_launch(hub_live::testing::asker("C", tmp.path()), None, None, false)
        .await;
    super::cleanup_once(&db, &clock, &data, &mcp.active_sessions())
        .await
        .unwrap();

    assert!(!a_old.exists());
    assert!(!a_old2.exists());
    assert!(a_new.is_file());
    assert!(drafts.join("A/sub").is_dir());
    assert!(!drafts.join("B").exists());
    assert!(!c_old.exists());
    assert!(drafts.join("C").is_dir());
    if linked {
        assert!(fs::symlink_metadata(drafts.join("A/link")).is_err());
        assert!(outside.join("keep.txt").is_file());
    }
}

#[tokio::test]
async fn cleanup_drops_the_sent_pictures_not_used_for_30_days() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let db = Db::new(store::open(&data).unwrap());
    let clock = ManualClock::new(NOW);
    let file = |name: &str, mtime: i64| {
        let p = data.join("attachments").join(name);
        write(&p, "x");
        set_mtime(&p, mtime);
        p
    };
    let old = file("old.png", NOW - 30 * DAY - 1);
    let left_over = file("0123.part", NOW - 31 * DAY);
    let kept = file("kept.png", NOW - 30 * DAY);
    let new = file("new.png", NOW - DAY);

    super::cleanup_once(&db, &clock, &data, &Default::default())
        .await
        .unwrap();

    assert!(!old.exists());
    assert!(!left_over.exists());
    assert!(kept.is_file());
    assert!(new.is_file());
}
