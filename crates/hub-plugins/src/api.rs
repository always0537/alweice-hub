//! `/api/plugins*` (PRD-53): thin HTTP wrappers around [`super::service::Plugins`], for a
//! browser only ([`allow_browser`]). What is installed runs in the user's agents, so this Hub's
//! token alone neither changes nor reads it.

use std::collections::BTreeMap;

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use hub_base::auth::{Auth, allow_browser};
use hub_base::body::{object, string_field};
use hub_base::error::{ApiError, internal};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::PluginsState;
use super::address::{self, Address, AddressError};
use super::errors;
use super::hub_list::HubList;
use super::places::PlaceError;
use super::project_sync::ProjectView;
use super::projects::NotSet;
use super::service::Refused;

const HUB_PATH: &str = "/api/plugins/hub";
const OUTSIDE_PATH: &str = "/api/plugins/outside/{agent}";
const JOBS_PATH: &str = "/api/plugins/jobs";
const CHECK_PATH: &str = "/api/plugins/check";
const MARKETPLACES_PATH: &str = "/api/plugins/marketplaces";
const MARKETPLACE_PATH: &str = "/api/plugins/marketplaces/{id}";
const REFRESH_PATH: &str = "/api/plugins/marketplaces/{id}/refresh";
const MARKETPLACE_AUTO_PATH: &str = "/api/plugins/marketplaces/{id}/auto-update";
const INSTALLED_PATH: &str = "/api/plugins/installed";
const INSTALLED_ONE_PATH: &str = "/api/plugins/installed/{name}";
const UPDATE_PATH: &str = "/api/plugins/installed/{name}/update";
const AUTO_PATH: &str = "/api/plugins/installed/{name}/auto-update";
const SWITCH_PATH: &str = "/api/plugins/installed/{name}/agents/{agent}";
const SETTLE_PATH: &str = "/api/plugins/installed/{name}/agents/{agent}/settle";
const MOVE_PATH: &str = "/api/plugins/move";
const PROJECT_PATH: &str = "/api/plugins/project";
const SESSION_PATH: &str = "/api/plugins/sessions/{id}";
const SESSION_ONE_PATH: &str = "/api/plugins/sessions/{id}/{name}";

pub(crate) fn routes() -> Router<PluginsState> {
    Router::new()
        .route(HUB_PATH, get(hub_list))
        .route(OUTSIDE_PATH, get(outside))
        .route(JOBS_PATH, get(jobs))
        .route(CHECK_PATH, post(check))
        .route(MARKETPLACES_PATH, post(add_marketplace))
        .route(MARKETPLACE_PATH, delete(remove_marketplace))
        .route(REFRESH_PATH, post(refresh_marketplace))
        .route(MARKETPLACE_AUTO_PATH, put(set_marketplace_auto))
        .route(INSTALLED_PATH, post(install))
        .route(INSTALLED_ONE_PATH, delete(uninstall))
        .route(UPDATE_PATH, post(update))
        .route(AUTO_PATH, put(set_plugin_auto))
        .route(SWITCH_PATH, put(switch))
        .route(SETTLE_PATH, post(settle))
        .route(MOVE_PATH, post(move_to_hub))
        .route(PROJECT_PATH, put(set_in_listed))
        .route(SESSION_PATH, get(in_session))
        .route(SESSION_ONE_PATH, put(set_in_project))
}

impl PluginsState {
    /// Logs what went wrong and returns the 500 to send. `context` and `err` must not hold
    /// secrets.
    fn internal(&self, context: &str, err: impl std::fmt::Display) -> ApiError {
        internal(&self.log, context, err)
    }
}

/// `202 {"job":"…"}`, or why there is none.
fn started(state: &PluginsState, job: Result<String, Refused>) -> Response {
    match job {
        Ok(id) => (StatusCode::ACCEPTED, Json(json!({ "job": id }))).into_response(),
        Err(refused) => refusal(state, refused),
    }
}

/// `204`, or why nothing was done.
fn done(state: &PluginsState, done: Result<(), Refused>) -> Response {
    match done {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(state, refused),
    }
}

fn refusal(state: &PluginsState, refused: Refused) -> Response {
    match refused {
        Refused::AlreadyAdded => errors::marketplace_already_added(),
        Refused::NoGit => ApiError::git_not_found(),
        Refused::NotFound => ApiError::not_found(),
        Refused::Busy => errors::marketplace_busy(),
        Refused::Installed(names) => errors::plugins_installed(&names.join(", ")),
        Refused::AlreadyInstalled => errors::plugin_already_installed(),
        Refused::Removing => errors::plugin_removing(),
        Refused::SameName => errors::plugin_same_name(),
        Refused::CantInstall => errors::cant_install_plugin(),
        Refused::NoUpdate => errors::no_plugin_update(),
        Refused::NothingToMove => errors::nothing_to_move(),
        Refused::NoAgents => errors::no_agents_for_plugin(),
        Refused::Unavailable(hint) => errors::agent_unavailable(hint),
        Refused::Stopping => errors::shutting_down(),
        Refused::Internal(e) => state.internal("plugins", e),
    }
    .into_response()
}

#[derive(Serialize)]
struct HubBody {
    #[serde(flatten)]
    list: HubList,
    projects: Vec<ProjectView>,
}

/// `GET /api/plugins/hub`: see [`super::hub_list`] and [`super::project_sync`]. Asks no agent and
/// runs no git.
async fn hub_list(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let read = tokio::try_join!(state.plugins.hub_list(), state.project_plugins.projects());
    match read {
        Ok((list, projects)) => Json(HubBody { list, projects }).into_response(),
        Err(e) => state.internal("list the Hub's plugins", e).into_response(),
    }
}

#[derive(Deserialize)]
struct OutsideQuery {
    project: Option<String>,
}

/// `GET /api/plugins/outside/{agent}`, or with `?project=<key>` for a project in
/// `GET /api/plugins/hub`: see [`super::outside`]. Runs the CLI of that agent.
async fn outside(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(agent): Path<String>,
    query: Result<Query<OutsideQuery>, QueryRejection>,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let Ok(Query(OutsideQuery { project })) = query else {
        return ApiError::bad_request("Bad query.").into_response();
    };
    match state.plugins.outside(&agent, project.as_deref()).await {
        Ok(Some(outside)) => Json(outside).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(e) => state
            .internal("list an agent's own plugins", e)
            .into_response(),
    }
}

/// `GET /api/plugins/jobs`: `{"jobs":[…],"checks":[…]}`. Asks no agent and reads no marketplace, so the web
/// app can call it as often as it hears of a change.
async fn jobs(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    Json(state.plugins.progress()).into_response()
}

/// `POST /api/plugins/check` with `{}`: see [`super::checks`] and [`super::fill`]. `202` without a body, also when
/// there is nothing to check.
async fn check(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers).and_then(|()| object(body)) {
        return e.into_response();
    }
    match state.plugins.check().await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(refused) => refusal(&state, refused),
    }
}

/// `POST /api/plugins/marketplaces` with `{"url":"owner/repo"}`.
async fn add_marketplace(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let address = allow_browser(auth.as_deref(), &headers).and_then(|()| read_address(body));
    match address {
        Ok(address) => started(&state, state.plugins.add(address).await),
        Err(e) => e.into_response(),
    }
}

fn read_address(body: Result<Bytes, BytesRejection>) -> Result<Address, ApiError> {
    let body = object(body)?;
    address::parse(string_field(&body, "url")?.trim()).map_err(|e| match e {
        AddressError::Bad => errors::bad_url(),
        AddressError::HasSecret => errors::url_has_secret(),
    })
}

/// `POST /api/plugins/marketplaces/{id}/refresh` with `{}`.
async fn refresh_marketplace(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match allow_browser(auth.as_deref(), &headers).and_then(|()| object(body)) {
        Ok(_) => started(&state, state.plugins.refresh(id).await),
        Err(e) => e.into_response(),
    }
}

/// `DELETE /api/plugins/marketplaces/{id}`: not a job, as nothing is downloaded and no agent
/// asked.
async fn remove_marketplace(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    done(&state, state.plugins.remove(id).await)
}

/// `PUT /api/plugins/marketplaces/{id}/auto-update` with `{"on":false}`: whether it is checked every
/// hour. Not a job; waits for no check.
async fn set_marketplace_auto(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match allow_browser(auth.as_deref(), &headers).and_then(|()| read_on(body)) {
        Ok(on) => done(&state, state.plugins.set_marketplace_auto(id, on).await),
        Err(e) => e.into_response(),
    }
}

/// `PUT /api/plugins/installed/{name}/auto-update` with `{"on":false}`: whether the plugin updates
/// itself. Not a job; waits for no update.
async fn set_plugin_auto(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match allow_browser(auth.as_deref(), &headers).and_then(|()| read_on(body)) {
        Ok(on) => done(&state, state.plugins.set_plugin_auto(name, on).await),
        Err(e) => e.into_response(),
    }
}

/// `POST /api/plugins/installed` with `{"marketplace":"…","plugin":"jira"}`. Asks every agent
/// first, which runs their CLIs.
async fn install(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let read = || {
        allow_browser(auth.as_deref(), &headers)?;
        let body = object(body)?;
        let text = |key: &str| string_field(&body, key).map(str::to_string);
        Ok::<_, ApiError>((text("marketplace")?, text("plugin")?))
    };
    match read() {
        Ok((marketplace, plugin)) => {
            started(&state, state.plugins.install(marketplace, plugin).await)
        }
        Err(e) => e.into_response(),
    }
}

/// `POST /api/plugins/installed/{name}/update` with `{}`: a job, for every agent. Asks no agent.
async fn update(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match allow_browser(auth.as_deref(), &headers).and_then(|()| object(body)) {
        Ok(_) => started(&state, state.plugins.update(name).await),
        Err(e) => e.into_response(),
    }
}

/// `PUT /api/plugins/installed/{name}/agents/{agent}` with `{"on":false}`: a job. Asks no agent:
/// what stops the switch is for the job to say.
async fn switch(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path((name, agent)): Path<(String, String)>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match allow_browser(auth.as_deref(), &headers).and_then(|()| read_on(body)) {
        Ok(on) => started(&state, state.plugins.switch(name, agent, on).await),
        Err(e) => e.into_response(),
    }
}

fn read_on(body: Result<Bytes, BytesRejection>) -> Result<bool, ApiError> {
    let on = object(body)?.get("on").and_then(Value::as_bool);
    on.ok_or_else(|| ApiError::bad_request("\"on\" must be true or false."))
}

/// `POST /api/plugins/installed/{name}/agents/{agent}/settle` with `{}`: a job that brings that
/// agent to what the store has. Asks the agent first, which runs its CLI.
async fn settle(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path((name, agent)): Path<(String, String)>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    match allow_browser(auth.as_deref(), &headers).and_then(|()| object(body)) {
        Ok(_) => started(&state, state.plugins.settle(name, agent).await),
        Err(e) => e.into_response(),
    }
}

/// `POST /api/plugins/move` with `{"marketplace":"…","plugin":"jira","agents":["01H…"]}`: a job
/// that puts the Hub's plugin in the place of the user's own in those agents, and installs one
/// that is new in the Hub in the others too. Asks every agent first, which runs their CLIs. With
/// `"project":"<key>"` and exactly one agent, it is about what that agent has for this one project
/// only; no other agent is asked then.
async fn move_to_hub(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let read = || {
        allow_browser(auth.as_deref(), &headers)?;
        let body = object(body)?;
        let text = |key: &str| string_field(&body, key).map(str::to_string);
        let agents = body.get("agents").and_then(Value::as_array);
        let agents = agents.and_then(|agents| {
            let ids = agents.iter().map(|id| id.as_str().map(str::to_string));
            ids.collect::<Option<Vec<String>>>()
        });
        let agents =
            agents.ok_or_else(|| ApiError::bad_request("\"agents\" must be a list of strings."))?;
        let project = match body.contains_key("project") {
            true => Some(text("project")?),
            false => None,
        };
        if project.is_some() && agents.len() != 1 {
            let why = "\"agents\" must be exactly one for a project.";
            return Err(ApiError::bad_request(why));
        }
        Ok::<_, ApiError>((text("marketplace")?, text("plugin")?, agents, project))
    };
    match read() {
        Ok((marketplace, plugin, agents, project)) => {
            let plugins = &state.plugins;
            let job = plugins.move_to_hub(marketplace, plugin, agents, project);
            started(&state, job.await)
        }
        Err(e) => e.into_response(),
    }
}

/// `DELETE /api/plugins/installed/{name}`: a job, as every agent is asked and changed.
async fn uninstall(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    match allow_browser(auth.as_deref(), &headers) {
        Ok(()) => started(&state, state.plugins.uninstall(name).await),
        Err(e) => e.into_response(),
    }
}

/// `GET /api/plugins/sessions/{id}`: see [`super::project_view`]. Runs the CLI of the session's
/// agent.
async fn in_session(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Err(e) = allow_browser(auth.as_deref(), &headers) {
        return e.into_response();
    }
    let (agent, cwd) = match state.places.place_of(&id).await {
        Ok(place) => place,
        Err(e) => return no_place(&state, e).into_response(),
    };
    match state.project_plugins.view(&agent, &cwd).await {
        Ok(Some(mut view)) => {
            if let Some(set) = view.set.take() {
                view.restart = match needs_restart(&state, &id, set).await {
                    Ok(restart) => restart,
                    Err(e) => return e.into_response(),
                };
            }
            Json(view).into_response()
        }
        // The agent was removed meanwhile, and its sessions with it.
        Ok(None) => errors::session_not_found().into_response(),
        Err(e) => state
            .internal("list a session's plugins", e)
            .into_response(),
    }
}

/// `PUT /api/plugins/sessions/{id}/{name}` with `{"on":true}`, or `null` to follow the default:
/// for the session's project, in its agent. Asks no agent, and is no job.
async fn set_in_project(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    Path((id, name)): Path<(String, String)>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let read = || {
        allow_browser(auth.as_deref(), &headers)?;
        on_field(&object(body)?)
    };
    let on = match read() {
        Ok(on) => on,
        Err(e) => return e.into_response(),
    };
    let (agent, cwd) = match state.places.place_of(&id).await {
        Ok(place) => place,
        Err(e) => return no_place(&state, e).into_response(),
    };
    match state.project_plugins.set(&agent, &cwd, name, on).await {
        Ok(set) => match needs_restart(&state, &id, set).await {
            Ok(restart) => Json(json!({ "set": on, "restart": restart })).into_response(),
            Err(e) => e.into_response(),
        },
        Err(why) => not_set(&state, why),
    }
}

/// `PUT /api/plugins/project` with `{"project":"…","kind":"…","plugin":"jira","on":true}`, or
/// `null` to follow what is set everywhere: for a project in `GET /api/plugins/hub`, by its key, in
/// every agent of the kind. `{"set":true,"problems":[…]}`: what keeps its files from saying so.
async fn set_in_listed(
    State(state): State<PluginsState>,
    auth: Option<Extension<Auth>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let read = || {
        allow_browser(auth.as_deref(), &headers)?;
        let body = object(body)?;
        let text = |key: &str| string_field(&body, key).map(str::to_string);
        let on = on_field(&body)?;
        Ok::<_, ApiError>((text("project")?, text("kind")?, text("plugin")?, on))
    };
    let (project, kind, plugin, on) = match read() {
        Ok(read) => read,
        Err(e) => return e.into_response(),
    };
    let plugins = &state.project_plugins;
    match plugins.set_listed(project, kind, plugin, on).await {
        Ok(problems) => Json(json!({ "set": on, "problems": problems })).into_response(),
        Err(why) => not_set(&state, why),
    }
}

/// What a project's plugin is to be; `None` when nothing is to be set.
fn on_field(body: &Map<String, Value>) -> Result<Option<bool>, ApiError> {
    match body.get("on") {
        Some(Value::Bool(on)) => Ok(Some(*on)),
        Some(Value::Null) => Ok(None),
        _ => Err(ApiError::bad_request("\"on\" must be true, false or null.")),
    }
}

fn no_place(state: &PluginsState, why: PlaceError) -> ApiError {
    match why {
        PlaceError::NotFound => errors::session_not_found(),
        PlaceError::Internal(detail) => state.internal("plugins", detail),
    }
}

fn not_set(state: &PluginsState, why: NotSet) -> Response {
    match why {
        NotSet::NotFound => ApiError::not_found(),
        NotSet::Removing => errors::plugin_removing(),
        NotSet::NoProject(why) => errors::no_project(&why),
        NotSet::Failed(why) => {
            let e = errors::internal_because(&why);
            state.internal("set a project's plugin", &e.message);
            e
        }
    }
    .into_response()
}

/// Whether the session `id` would be given other switches if it started now. `set` is what is set
/// for its project.
async fn needs_restart(
    state: &PluginsState,
    id: &str,
    set: BTreeMap<String, bool>,
) -> Result<bool, ApiError> {
    let given = state.project_plugins.given(set).await;
    let given = given.map_err(|e| state.internal("read a project's plugins", e))?;
    let started_with = state.places.switches_of(id);
    Ok(started_with.is_some_and(|started_with| started_with != given))
}
