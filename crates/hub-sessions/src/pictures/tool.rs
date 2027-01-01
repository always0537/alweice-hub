use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hub_agent_base::agent_mcp::{RENDER_HTML, picture_shown};
use serde_json::{Value, json};

use super::DRAFTS_DIR;
use super::check::{Refused, first_external};
use crate::agent_mcp::{AgentTool, ToolContext, ToolError, ToolOutcome, ToolPrep};
use hub_base::Db;
use hub_base::clock::Clock;

const MAX_BYTES: u64 = 1_048_576;

const MAX_TITLE_CHARS: usize = 200;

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

const NEEDS_PATH: &str = "render_html needs a path.";

const SAVE_FAILED: &str = "Alweice Hub could not save the picture: ";

pub(crate) struct RenderHtml {
    db: Db,
    clock: Arc<dyn Clock>,
    save_fail: bool,
}

struct Checked {
    path: String,
    title: Option<String>,
    html: Vec<u8>,
}

impl RenderHtml {
    pub(crate) fn new(db: Db, clock: Arc<dyn Clock>, save_fail: bool) -> RenderHtml {
        RenderHtml {
            db,
            clock,
            save_fail,
        }
    }

    async fn save(&self, session: String, file: Checked) -> Result<String, String> {
        if self.save_fail {
            return Err("HUB_TEST_PICTURE_SAVE_FAIL is set".to_string());
        }
        let id = hub_base::ids::new_hex_id();
        let created_at = self.clock.now() * 1000;
        let row_id = id.clone();
        self.db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO pictures (id, session, title, path, html, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        row_id, session, file.title, file.path, file.html, created_at
                    ],
                )
            })
            .await?;
        Ok(id)
    }
}

pub(crate) fn drafts_dir(data_dir: &Path, session: &str) -> PathBuf {
    data_dir.join(DRAFTS_DIR).join(session)
}

#[async_trait::async_trait]
impl AgentTool for RenderHtml {
    fn name(&self) -> &'static str {
        RENDER_HTML
    }

    fn description(&self) -> &'static str {
        DESCRIPTION
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the .html file to show"},
                "title": {"type": "string", "description": "Short title shown above the picture"},
            },
            "required": ["path"],
        })
    }

    fn auto_allow(&self) -> bool {
        true
    }

    /// An agent could load a `*.md` or a dot item left in the top level as rules or settings.
    fn prepare(&self, ctx: &ToolContext) -> Result<ToolPrep, ToolError> {
        let drafts = drafts_dir(&ctx.data_dir, &ctx.session);
        fs::create_dir_all(&drafts).map_err(|e| {
            ToolError(format!(
                "Could not make the drafts folder {}: {e}",
                drafts.display()
            ))
        })?;
        clean_drafts_top(&drafts);
        let guide = GUIDE.replace("{drafts}", &drafts.display().to_string());
        Ok(ToolPrep {
            extra_dirs: vec![drafts],
            guide: Some(guide),
        })
    }

    async fn call(&self, ctx: &ToolContext, args: Value) -> ToolOutcome {
        let Some(path) = args
            .get("path")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
        else {
            return ToolOutcome::Err(NEEDS_PATH.to_string());
        };
        let title = args
            .get("title")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(|t| t.chars().take(MAX_TITLE_CHARS).collect::<String>());
        let path = path.to_string();
        let cwd = ctx.cwd.clone();
        let drafts = drafts_dir(&ctx.data_dir, &ctx.session);
        let checked = tokio::task::spawn_blocking(move || {
            check_file(&path, &cwd, &drafts).map(|html| (path, html))
        })
        .await;
        let (path, html) = match checked {
            Ok(Ok(ok)) => ok,
            Ok(Err(refused)) => return ToolOutcome::Err(refused),
            Err(e) => return ToolOutcome::Err(format!("{SAVE_FAILED}{e}")),
        };
        let file = Checked { path, title, html };
        match self.save(ctx.session.clone(), file).await {
            Ok(id) => ToolOutcome::Ok(picture_shown(&id)),
            Err(e) => ToolOutcome::Err(format!("{SAVE_FAILED}{e}")),
        }
    }
}

fn check_file(path: &str, cwd: &Path, drafts: &Path) -> Result<Vec<u8>, String> {
    let not_found = || format!("File not found: {path}");
    // Follows symbolic links: where the file really is counts.
    let real = cwd.join(path).canonicalize().map_err(|_| not_found())?;
    let meta = fs::metadata(&real).map_err(|_| not_found())?;
    if !meta.is_file() {
        return Err(not_found());
    }
    let inside = [cwd, drafts]
        .iter()
        .filter_map(|dir| dir.canonicalize().ok())
        .any(|dir| real.starts_with(dir));
    if !inside {
        return Err(format!(
            "Only .html files in the working folder or in {} are accepted: {path}",
            drafts.display()
        ));
    }
    let html_ext = real
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    if !html_ext {
        return Err(format!("Not an .html file: {path}"));
    }
    let too_big = |n: u64| format!("{path} is {n} bytes; the limit is 1 MB.");
    let empty = || format!("The file is empty: {path}");
    match meta.len() {
        0 => return Err(empty()),
        n if n > MAX_BYTES => return Err(too_big(n)),
        _ => {}
    }
    let mut file = fs::File::open(&real).map_err(|_| not_found())?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| not_found())?;
    // The file may have changed since its size was looked at.
    let read = bytes.len() as u64;
    if read == 0 {
        return Err(empty());
    }
    if read > MAX_BYTES {
        let now = file.metadata().map_or(read, |m| m.len()).max(read);
        return Err(too_big(now));
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Err(format!("The file is not UTF-8 text: {path}"));
    };
    match first_external(text) {
        None => Ok(bytes),
        Some(Refused::Address(url)) => Err(format!(
            "Pictures can only load https:// and data: URLs: {url}. Use the full https:// \
             address, or put it inline."
        )),
        Some(Refused::Embedded(url)) => Err(format!(
            "Pictures cannot use <object> or <embed> with an outside address: {url}. Use \
             <iframe> or <img>."
        )),
    }
}

fn clean_drafts_top(drafts: &Path) {
    let Ok(entries) = fs::read_dir(drafts) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_md = Path::new(&*name)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
        if !name.starts_with('.') && !is_md {
            continue;
        }
        remove_item(&path);
    }
}

fn remove_item(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        // A link to a folder is a directory entry on Windows.
        if fs::remove_file(path).is_err() {
            let _ = fs::remove_dir(path);
        }
    } else if meta.is_dir() {
        // Does not follow the links inside.
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
}
