use axum::Router;
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::get;

pub(crate) fn routes(licenses: &'static str) -> Router {
    Router::new().route("/api/licenses", get(async move || answer(licenses)))
}

fn answer(licenses: &'static str) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        licenses,
    )
}
