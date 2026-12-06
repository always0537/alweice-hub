//! The status window. Closing destroys it (it is rebuilt when opened again) and leaves the app
//! running in the background.

use std::sync::Arc;

use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Url, WebviewUrl, WebviewWindowBuilder};

use crate::shared::Shared;

pub const LABEL: &str = "main";
const TITLE: &str = "Alweice Hub";

/// Tauri serves the bundled UI from `http://tauri.localhost` on Windows (`https` when the
/// window asks for it) and from `tauri://localhost` elsewhere.
const USE_HTTPS_SCHEME: bool = false;

/// Only the bundled UI may load in the window.
pub fn is_app_url(url: &Url) -> bool {
    let expected = if cfg!(windows) {
        let scheme = if USE_HTTPS_SCHEME { "https" } else { "http" };
        (scheme, "tauri.localhost")
    } else {
        ("tauri", "localhost")
    };
    url.scheme() == expected.0 && url.host_str() == Some(expected.1) && url.port().is_none()
}

fn shared(app: &AppHandle) -> Arc<Shared> {
    app.state::<Arc<Shared>>().inner().clone()
}

/// Shows the window, making it when there is none.
pub fn open(app: &AppHandle) {
    let shared = shared(app);
    if shared.is_quitting() {
        return;
    }
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        shared.log("window shown");
    } else {
        let built = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
            .title(TITLE)
            .inner_size(640.0, 400.0)
            .use_https_scheme(USE_HTTPS_SCHEME)
            .on_navigation(is_app_url)
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .build();
        match built {
            Ok(_) => shared.log("window opened"),
            Err(e) => {
                shared.log(&format!("cannot open the window: {e}"));
                return;
            }
        }
    }
    shared.update_record(|r| r.window_open = true);
}

/// The window is gone. During Quit, `windowOpen` was already written and stays.
pub fn destroyed(app: &AppHandle) {
    let shared = shared(app);
    if shared.is_quitting() {
        return;
    }
    shared.update_record(|r| r.window_open = false);
    shared.log("window closed");
}

pub fn is_open(app: &AppHandle) -> bool {
    app.get_webview_window(LABEL).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bundled_ui_is_allowed() {
        let ok = Url::parse("http://tauri.localhost/index.html").unwrap();
        assert!(is_app_url(&ok));
        for bad in [
            "https://tauri.localhost/",
            "http://tauri.localhost:8080/",
            "http://example.com/",
            "http://127.0.0.1:7800/api/hub",
            "file:///C:/Windows/",
        ] {
            assert!(!is_app_url(&Url::parse(bad).unwrap()), "{bad}");
        }
    }
}
