use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hub_base::random_secret;
use hub_base::testing::{Client, browser, wait_until};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::fake_mcp::{Call, Mcp, message, step_of, token_of};
use crate::service::{Service, jira};

const WAIT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Step {
    Probe,
    Metadata,
    Register,
    Exchange,
    Renew,
    Revoke,
    Initialize,
    Initialized,
    List,
    Account,
    Call,
    Api,
}

#[derive(Debug, Clone)]
pub enum Reply {
    Result(Value),
    RpcError(String),
    OAuthError(String, String),
    Status(u16),
    EventStream { status: u16, open: bool },
    Redirect(u16),
    Drop,
    Garbled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Registration,
    Revocation,
    S256,
    ResourceMetadata,
}

#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    headers: Vec<(String, String)>,
    pub body: Value,
}

impl Seen {
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut headers = self.headers.iter();
        let found = headers.find(|(n, _)| n.eq_ignore_ascii_case(name));
        found.map(|(_, value)| value.as_str())
    }
}

pub struct Held(Arc<Gate>);

#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    fn set(&self, change: impl FnOnce(&mut (bool, bool))) {
        change(&mut lock(&self.state));
        self.changed.notify_all();
    }

    fn pass(&self) {
        self.set(|state| state.0 = true);
        let state = lock(&self.state);
        let _released = self.changed.wait_while(state, |state| !state.1);
    }
}

impl Held {
    pub fn reached(&self) {
        let state = lock(&self.0.state);
        let waited = self.0.changed.wait_timeout_while(state, WAIT, |s| !s.0);
        let (state, _) = waited.unwrap_or_else(PoisonError::into_inner);
        assert!(state.0, "no request came to be held");
    }

    pub fn release(&self) {
        self.0.set(|state| state.1 = true);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.release();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub(super) struct Person {
    pub(super) id: String,
    pub(super) name: String,
}

struct Grant {
    person: Option<Person>,
    client_id: String,
    redirect_uri: String,
    challenge: String,
}

#[derive(Default)]
pub(super) struct State {
    seen: Vec<(Step, Seen)>,
    replies: HashMap<Step, VecDeque<Reply>>,
    holds: Vec<(Step, Arc<Gate>)>,
    without: HashSet<Part>,
    names_issuer: bool,
    codes: HashMap<String, Grant>,
    access: HashSet<String>,
    refresh: HashSet<String>,
    person: Option<Person>,
    people: HashMap<String, Person>,
    newest_access: String,
    newest_refresh: String,
    lasts: Option<i64>,
    secrets: Vec<String>,
    elsewhere: usize,
    pub(super) mcp: Mcp,
}

pub(super) struct Shared {
    pub(super) base: String,
    other: String,
    state: Mutex<State>,
    stop: AtomicBool,
}

pub struct FakeService {
    shared: Arc<Shared>,
    ports: [u16; 2],
}

pub(super) enum Out {
    Json(u16, Value),
    Text(u16, &'static str),
    Challenge(Option<String>),
    Message(Value),
    Stream(u16, bool),
    Session(String, Value),
    Redirect(u16),
    Drop,
}

impl FakeService {
    pub fn start() -> FakeService {
        let listen = || TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let listeners = [listen(), listen()];
        let ports = listeners
            .each_ref()
            .map(|listener| listener.local_addr().unwrap().port());
        let [base, other] = ports.map(|port| format!("http://127.0.0.1:{port}"));
        let shared = Arc::new(Shared {
            base,
            other,
            state: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let [here, elsewhere] = listeners;
        let state = shared.clone();
        accept(here, shared.clone(), move |stream| serve(stream, &state));
        let state = shared.clone();
        accept(elsewhere, shared.clone(), move |stream| {
            lock(&state.state).elsewhere += 1;
            drop(stream);
        });
        FakeService { shared, ports }
    }

    pub fn service(&self) -> Service {
        Service {
            url: format!("{}/mcp", self.shared.base),
            ..jira()
        }
    }

    pub fn service_with_api(&self, id: &str) -> Service {
        Service {
            id: id.to_string(),
            api: Some(format!("{}/api", self.shared.base)),
            ..self.service()
        }
    }

    pub fn own_revoke_url(&self) -> String {
        format!("{}/own-revoke", self.shared.base)
    }

    pub fn own_grant_url(&self) -> String {
        format!("{}/applications/{{clientId}}/grant", self.shared.base)
    }

    pub fn issuer(&self) -> String {
        self.shared.issuer()
    }

    pub fn name_issuer(&self) {
        self.state().names_issuer = true;
    }

    pub fn close(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        for port in self.ports {
            let _ = TcpStream::connect(("127.0.0.1", port));
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.shared.state)
    }

    pub fn authorize(&self, url: &str) -> String {
        let (page, query) = url.split_once('?').unwrap();
        assert_eq!(page, format!("{}/authorize", self.shared.base));
        let query = fields(query);
        let field = |name: &str| query[name].as_str().unwrap().to_string();
        let mut state = self.state();
        let grant = Grant {
            person: state.person.clone(),
            client_id: field("client_id"),
            redirect_uri: field("redirect_uri"),
            challenge: field("code_challenge"),
        };
        let code = random_secret();
        state.secrets.push(code.clone());
        state.codes.insert(code.clone(), grant);
        code
    }

    pub fn sign_in(&self, core: &Client, cookie: &str) {
        self.sign_in_to(&self.service().id, core, cookie);
    }

    pub fn sign_in_to(&self, service: &str, core: &Client, cookie: &str) {
        self.sign_in_account(&first_account(core, cookie, service), core, cookie);
    }

    pub fn sign_in_account(&self, account: &str, core: &Client, cookie: &str) {
        let path = format!("/api/services/accounts/{account}/connect");
        let r = browser(core, cookie, "POST", &path, Some("{}"));
        assert_eq!(r.status, 200, "{}", r.body);
        let url = r.json()["url"].as_str().unwrap().to_string();
        let body = json!({ "state": state_of(&url), "code": self.authorize(&url) }).to_string();
        let r = browser(core, cookie, "POST", "/api/services/callback", Some(&body));
        assert_eq!(r.status, 200, "{}", r.body);
        wait_until("the tools and the account", || {
            let services = services(core, cookie);
            let mut accounts = services
                .iter()
                .flat_map(|s| s["accounts"].as_array().unwrap());
            let now = accounts.find(|now| now["id"] == account).unwrap();
            now["listedAt"].is_i64() && now["signedInAs"].is_string()
        });
    }

    pub fn seen(&self, step: Step) -> Vec<Seen> {
        let state = self.state();
        let of_step = state.seen.iter().filter(|(s, _)| *s == step);
        of_step.map(|(_, seen)| seen.clone()).collect()
    }

    pub fn calls(&self) -> Vec<Call> {
        let call = |seen: Seen| Call {
            tool: seen.body["params"]["name"].as_str().unwrap().to_string(),
            args: seen.body["params"]["arguments"].clone(),
            token: token_of(&seen).unwrap().to_string(),
        };
        self.seen(Step::Call).into_iter().map(call).collect()
    }

    pub fn set_tools(&self, tools: Vec<Value>) {
        self.state().mcp.tools = tools;
    }

    pub fn page_size(&self, tools: usize) {
        self.state().mcp.page_size = tools;
    }

    pub fn sse(&self, on: bool) {
        self.state().mcp.sse = on;
    }

    pub fn set_account(&self, name: &str, site: &str) {
        let mut state = self.state();
        state.mcp.account = name.to_string();
        state.mcp.site = site.to_string();
    }

    pub fn set_person(&self, id: &str, name: &str) {
        let (id, name) = (id.to_string(), name.to_string());
        self.state().person = Some(Person { id, name });
    }

    pub fn hold(&self, step: Step) -> Held {
        let gate = Arc::<Gate>::default();
        self.state().holds.push((step, gate.clone()));
        Held(gate)
    }

    pub fn answer_next(&self, step: Step, reply: Reply) {
        let mut state = self.state();
        state.replies.entry(step).or_default().push_back(reply);
    }

    pub fn tokens_last(&self, secs: i64) {
        self.state().lasts = Some(secs);
    }

    pub fn expire(&self) {
        self.state().access.clear();
    }

    pub fn without(&self, part: Part) {
        self.state().without.insert(part);
    }

    pub fn elsewhere(&self) -> usize {
        self.state().elsewhere
    }

    pub fn newest_access_token(&self) -> String {
        self.state().newest_access.clone()
    }

    pub fn newest_refresh_token(&self) -> String {
        self.state().newest_refresh.clone()
    }

    pub fn secrets(&self) -> Vec<String> {
        self.state().secrets.clone()
    }

    pub fn resource(&self) -> Value {
        self.shared.resource()
    }
}

impl Drop for FakeService {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn requests(fake: &FakeService) -> usize {
    fake.state().seen.len()
}

fn services(core: &Client, cookie: &str) -> Vec<Value> {
    let r = browser(core, cookie, "GET", "/api/services", None);
    assert_eq!(r.status, 200, "{}", r.body);
    r.json()["services"].as_array().unwrap().clone()
}

pub fn first_account(core: &Client, cookie: &str, service: &str) -> String {
    let services = services(core, cookie);
    let service = services.iter().find(|s| s["id"] == service).unwrap();
    service["accounts"][0]["id"].as_str().unwrap().to_string()
}

pub fn state_of(url: &str) -> String {
    let (_, query) = url.split_once('?').unwrap();
    fields(query)["state"].as_str().unwrap().to_string()
}

fn accept(
    listener: TcpListener,
    shared: Arc<Shared>,
    serve: impl Fn(TcpStream) + Clone + Send + 'static,
) {
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if shared.stop.load(Ordering::SeqCst) {
                break;
            }
            let serve = serve.clone();
            thread::spawn(move || serve(stream));
        }
    });
}

fn fields(text: &str) -> Map<String, Value> {
    let pairs = text.split('&').filter_map(|pair| pair.split_once('='));
    pairs
        .map(|(name, value)| (name.to_string(), Value::from(decoded(value))))
        .collect()
}

fn decoded(text: &str) -> String {
    let mut bytes = text.bytes();
    let mut out = Vec::new();
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'+' => b' ',
            b'%' => {
                let hex = [bytes.next().unwrap(), bytes.next().unwrap()];
                u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap()
            }
            _ => byte,
        });
    }
    String::from_utf8(out).unwrap()
}

fn read(reader: &mut impl BufRead) -> Option<Seen> {
    let mut line = String::new();
    reader.read_line(&mut line).ok().filter(|n| *n > 0)?;
    let mut parts = line.split(' ');
    let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim_end().split_once(':') else {
            break;
        };
        headers.push((name.to_string(), value.trim().to_string()));
    }
    let mut seen = Seen {
        method,
        path,
        headers,
        body: Value::Null,
    };
    let length = seen.header("content-length").and_then(|v| v.parse().ok());
    let mut body = vec![0; length.unwrap_or(0)];
    reader.read_exact(&mut body).ok()?;
    let form = seen.header("content-type") == Some("application/x-www-form-urlencoded");
    seen.body = if form {
        Value::Object(fields(&String::from_utf8(body).unwrap()))
    } else {
        serde_json::from_slice(&body).unwrap_or_default()
    };
    Some(seen)
}

fn serve(mut stream: TcpStream, shared: &Shared) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let Some(seen) = read(&mut reader) else {
        return;
    };
    let sse = lock(&shared.state).mcp.sse;
    let out = shared.answer(&seen);
    let events = match &out {
        Out::Message(message) if sse => Some((200, Some(message), true)),
        Out::Stream(status, open) => Some((*status, None, *open)),
        _ => None,
    };
    if let Some((status, message, open)) = events {
        stream_events(&mut stream, status, message, open);
        let _ = reader.read_to_end(&mut Vec::new());
        return;
    }
    let base = &shared.other;
    let (status, header, body) = match out {
        Out::Drop | Out::Stream(..) => return,
        Out::Json(status, body) => (status, String::new(), body.to_string()),
        Out::Text(status, body) => (status, String::new(), body.to_string()),
        Out::Message(message) => (200, String::new(), message.to_string()),
        Out::Session(id, message) => {
            let header = format!("Mcp-Session-Id: {id}\r\n");
            (200, header, message.to_string())
        }
        Out::Challenge(metadata) => {
            let metadata = metadata.map(|url| format!(", resource_metadata=\"{url}\""));
            let metadata = metadata.unwrap_or_default();
            let header = format!("WWW-Authenticate: Bearer realm=\"OAuth\"{metadata}\r\n");
            (401, header, String::new())
        }
        Out::Redirect(status) => (status, format!("Location: {base}/there\r\n"), String::new()),
    };
    let length = body.len();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{header}\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    );
    // A socket closed with something unread may be reset, which can lose the answer.
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(WAIT));
    let _ = reader.read_to_end(&mut Vec::new());
}

fn stream_events(stream: &mut TcpStream, status: u16, message: Option<&Value>, open: bool) {
    let other = json!({ "jsonrpc": "2.0", "method": "notifications/message", "params": {} });
    let mut events = format!(": hello\n\ndata: {other}\n\n");
    if let Some(message) = message {
        let lines = serde_json::to_string_pretty(message).unwrap();
        events += &format!(
            "event: message\ndata: {}\n\n",
            lines.replace('\n', "\ndata: ")
        );
    }
    let end = if open { "" } else { "0\r\n\r\n" };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: text/event-stream\r\n\
         Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{events}\r\n{end}",
        events.len()
    );
    let _ = stream.set_read_timeout(Some(WAIT));
}

impl Shared {
    fn issuer(&self) -> String {
        format!("{}/tenant", self.base)
    }

    fn resource(&self) -> Value {
        let base = &self.base;
        json!({
            "resource": format!("{base}/mcp"),
            "authorization_servers": [self.issuer()],
        })
    }

    fn answer(&self, seen: &Seen) -> Out {
        let step = match (seen.method.as_str(), seen.path.as_str()) {
            ("GET" | "POST", path) if path.starts_with("/api/") => Step::Api,
            ("POST", "/mcp") if token_of(seen).is_none() => Step::Probe,
            ("POST", "/mcp") => match step_of(&seen.body) {
                Some(step) => step,
                None => return Out::Text(400, ""),
            },
            ("GET", path) if path.starts_with("/.well-known/") => Step::Metadata,
            ("POST", "/register") => Step::Register,
            ("POST", "/token") if seen.body["grant_type"] == "refresh_token" => Step::Renew,
            ("POST", "/token") => Step::Exchange,
            ("POST", "/revoke" | "/own-revoke") => Step::Revoke,
            ("DELETE", path) if path.starts_with("/applications/") => Step::Revoke,
            _ => return Out::Json(404, json!({})),
        };
        let (reply, gate) = {
            let mut state = lock(&self.state);
            for name in ["code", "code_verifier", "refresh_token", "token"] {
                if let Some(secret) = seen.body[name].as_str() {
                    state.secrets.push(secret.to_string());
                }
            }
            state.seen.push((step, seen.clone()));
            let reply = state.replies.get_mut(&step).and_then(VecDeque::pop_front);
            let held = state.holds.iter().position(|(s, _)| *s == step);
            (reply, held.map(|at| state.holds.remove(at).1))
        };
        if let Some(gate) = gate {
            gate.pass();
        }
        match reply {
            None => self.usual(step, seen),
            Some(Reply::Result(value)) if step.is_mcp() => {
                Out::Message(message(seen, "result", value))
            }
            Some(Reply::Result(value)) => Out::Json(200, value),
            Some(Reply::RpcError(text)) => {
                let error = json!({ "code": -32000, "message": text });
                Out::Message(message(seen, "error", error))
            }
            Some(Reply::OAuthError(code, description)) => Out::Json(
                400,
                json!({ "error": code, "error_description": description }),
            ),
            Some(Reply::Status(status)) => Out::Text(status, ""),
            Some(Reply::EventStream { status, open }) => Out::Stream(status, open),
            Some(Reply::Redirect(status)) => Out::Redirect(status),
            Some(Reply::Drop) => Out::Drop,
            Some(Reply::Garbled) => Out::Text(200, "<html>"),
        }
    }

    fn usual(&self, step: Step, seen: &Seen) -> Out {
        let base = &self.base;
        let mut state = lock(&self.state);
        match step {
            Step::Probe => {
                let named = !state.without.contains(&Part::ResourceMetadata);
                Out::Challenge(named.then(|| format!("{base}/.well-known/resource")))
            }
            Step::Metadata => match seen.path.as_str() {
                "/.well-known/resource" => Out::Json(200, self.resource()),
                "/.well-known/oauth-authorization-server/tenant"
                | "/.well-known/openid-configuration/tenant" => {
                    let mut server = server(base, &state.without);
                    server["issuer"] = json!(self.issuer());
                    if state.names_issuer {
                        server["authorization_response_iss_parameter_supported"] = json!(true);
                    }
                    Out::Json(200, server)
                }
                _ => Out::Json(404, json!({})),
            },
            Step::Register => {
                let id = format!("client-{}", random_secret());
                Out::Json(201, json!({ "client_id": id }))
            }
            Step::Exchange => state.exchange(&seen.body, &format!("{base}/mcp")),
            Step::Renew => {
                let old = seen.body["refresh_token"].as_str().unwrap_or_default();
                if state.refresh.remove(old) {
                    let person = state.people.get(old).cloned();
                    state.tokens(person)
                } else {
                    no_grant()
                }
            }
            Step::Revoke => {
                let token = seen.body["token"].as_str().unwrap_or_default();
                state.refresh.remove(token);
                state.access.remove(token);
                Out::Json(200, json!({}))
            }
            Step::Api if token_of(seen).is_some_and(|token| state.is_valid(token)) => {
                Out::Json(200, json!({}))
            }
            Step::Api => Out::Challenge(None),
            _ => state.mcp_answer(step, seen),
        }
    }
}

fn server(base: &str, without: &HashSet<Part>) -> Value {
    let mut server = json!({
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "registration_endpoint": format!("{base}/register"),
        "revocation_endpoint": format!("{base}/revoke"),
        "code_challenge_methods_supported": ["plain", "S256"],
    });
    for (part, name) in [
        (Part::Registration, "registration_endpoint"),
        (Part::Revocation, "revocation_endpoint"),
        (Part::S256, "code_challenge_methods_supported"),
    ] {
        if without.contains(&part) {
            server.as_object_mut().unwrap().remove(name);
        }
    }
    server
}

fn no_grant() -> Out {
    let description = "This grant is not valid.";
    let error = json!({ "error": "invalid_grant", "error_description": description });
    Out::Json(400, error)
}

impl Step {
    fn is_mcp(self) -> bool {
        matches!(
            self,
            Step::Initialize | Step::Initialized | Step::List | Step::Account | Step::Call
        )
    }
}

impl State {
    pub(super) fn person_with(&self, access: &str) -> Option<Person> {
        self.people.get(access).cloned()
    }

    pub(super) fn is_valid(&self, access: &str) -> bool {
        self.access.contains(access)
    }

    fn exchange(&mut self, form: &Value, resource: &str) -> Out {
        let code = form["code"].as_str().unwrap_or_default();
        let verifier = form["code_verifier"].as_str().unwrap_or_default();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier));
        let grant = self.codes.remove(code).filter(|grant| {
            form["client_id"] == grant.client_id
                && form["redirect_uri"] == grant.redirect_uri
                && form["resource"] == resource
                && challenge == grant.challenge
        });
        match grant {
            Some(grant) => self.tokens(grant.person),
            None => no_grant(),
        }
    }

    fn tokens(&mut self, person: Option<Person>) -> Out {
        let (access, refresh) = (random_secret(), random_secret());
        if let Some(person) = person {
            let of_person = [&access, &refresh].map(|token| (token.clone(), person.clone()));
            self.people.extend(of_person);
        }
        self.secrets.extend([access.clone(), refresh.clone()]);
        self.access.insert(access.clone());
        self.refresh.insert(refresh.clone());
        self.newest_access = access.clone();
        self.newest_refresh = refresh.clone();
        Out::Json(
            200,
            json!({
                "access_token": access,
                "refresh_token": refresh,
                "token_type": "Bearer",
                "expires_in": self.lasts.unwrap_or(3600),
            }),
        )
    }
}
