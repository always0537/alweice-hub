//! The other machines and what talks to them: adding and connecting machines over SSH and passing
//! requests on to them ([`machines`]), the event sockets and the relays ([`events`], [`relays`]),
//! the sessions started there ([`launches`]), the messages between sessions ([`messages`]), the
//! tools of the services those sessions get ([`service_tools`]), Web Push ([`push`]), the updates of
//! this Hub and the others ([`self_update`], [`update_api`]), what this Hub says of itself ([`hub`]) and the browsers signed in to it ([`devices`]).

pub mod devices;
mod errors;
pub mod events;
mod hooks;
pub mod hub;
pub mod launches;
pub mod machines;
pub mod messages;
pub mod push;
pub mod relays;
pub mod self_update;
pub mod service_tools;
mod state;
#[cfg(test)]
mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod update_api;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use hub_base::bus;
use hub_base::paths::PathRules;
use hub_base::store::Migration;
use hub_base::{Part, PartEnv};
use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::watch;

use machines::Machines;
use machines::datalink::DataLinks;
use machines::probes::Probes;
use machines::relay::Relay;
use messages::Messages;
use push::Push;
use relays::Relays;
use self_update::{SelfUpdate, Updater};
use service_tools::ServiceTools;
use update_api::Updates;

pub use hooks::Hooks;
pub use machines::paths::rules;
pub use state::MachinesState;

/// See `migrations/README.md`.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        number: 11,
        sql: include_str!("../migrations/0011_push.sql"),
    },
    Migration {
        number: 14,
        sql: include_str!("../migrations/0014_machines.sql"),
    },
    Migration {
        number: 24,
        sql: include_str!("../migrations/0024_machine_trusted_build.sql"),
    },
    Migration {
        number: 25,
        sql: include_str!("../migrations/0025_started.sql"),
    },
];

/// What this part needs of others. What it needs of the sessions it gets once those are made.
pub struct Deps {
    /// The rules of every part's paths: which of them are passed on to another machine, and how.
    pub rules: PathRules,
    /// How the core updates its own install.
    pub updater: Arc<dyn Updater>,
    /// How many browsers have an event socket open, here or at a Hub relaying this one.
    pub browsers: watch::Sender<usize>,
}

/// How long the part's stop waits for the event sockets to close.
const SOCKETS_GRACE: Duration = Duration::from_secs(2);

/// Makes the part. What waits for the routes to be up is left to [`MachinesState::connect`] and
/// [`MachinesState::follow`], and what needs the sessions to [`MachinesState::set_inbox`] and
/// [`MachinesState::set_notes`]. Its stop waits for the event sockets, which close once the server
/// stops; [`MachinesState::shutdown_links`] comes before it.
pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<MachinesState>, String> {
    let config = &env.config;
    let relays = Relays::new(deps.browsers.clone(), hooks.relay_grace());
    let services = Arc::new(ServiceTools::new(env.log.clone()));
    let messages = Arc::new(Messages::new(
        config.computer_name.clone(),
        env.log.clone(),
        relays.clone(),
        services.clone(),
        hooks.mail_wait(),
        hooks.request_wait(),
    ));
    let push = Arc::new(Push::new(
        env.db.clone(),
        env.log.clone(),
        env.clock.clone(),
    ));
    let machines = {
        let rows = machines::load(&env.db).await?;
        let ssh = hooks.ssh(config.data_dir.clone(), config.askpass_exe.clone());
        // Weak: the bus must not outlive the server for this.
        let bus = Arc::downgrade(&env.bus);
        let http = machines::http_client();
        Arc::new(Machines::new(
            rows,
            machines::Setup {
                remote: Arc::new(machines::SshRemote {
                    ssh: ssh.clone(),
                    http: http.clone(),
                }),
                ssh,
                http,
                db: env.db.clone(),
                log: env.log.clone(),
                publish: Arc::new(move |kind: &str, data: serde_json::Value| {
                    if let Some(bus) = bus.upgrade() {
                        bus.publish(kind, None, data);
                    }
                }),
                start_wait: hooks.remote_start_wait(),
                data_links: true,
                releases: Some(deps.updater.clone()),
            },
        ))
    };
    messages.set_machines((*machines).clone());
    // The relays give the notifier the notices of this Hub's sessions on the remote machines
    // (DESIGN-34 I3), and of those machines' plugins (DESIGN-67 I4).
    let (remote_tx, remote_notices) = unbounded_channel();
    // Before the machines connect: it follows their states from the bus.
    let relay = Relay::start(
        (*machines).clone(),
        Arc::downgrade(&env.bus),
        remote_tx,
        messages.clone(),
        deps.browsers.subscribe(),
        env.hooks.events_capacity().unwrap_or(bus::DEFAULT_CAPACITY),
    );
    let plan = update_api::read_plan(&config.data_dir, &env.log);
    let datalinks = DataLinks::new((*machines).clone(), env.hooks.version().to_string());
    let state = MachinesState {
        config: env.config.clone(),
        db: env.db.clone(),
        log: env.log.clone(),
        clock: env.clock.clone(),
        auth: env.auth.clone(),
        bus: env.bus.clone(),
        closing: env.closing.clone(),
        stop_requested: env.stop_requested.clone(),
        rules: deps.rules,
        hooks,
        base_hooks: env.hooks.clone(),
        received: Arc::default(),
        messages,
        services,
        sockets: watch::channel(0).0,
        browsers: deps.browsers,
        relays,
        push,
        remote_notices: Arc::new(Mutex::new(Some(remote_notices))),
        machines,
        datalinks,
        relay,
        probes: Arc::new(Probes::new(env.clock.clone())),
        add_jobs: Arc::default(),
        self_update: Arc::new(SelfUpdate::new(deps.updater)),
        updates: Arc::new(Updates::new(plan.clone())),
        plan,
    };
    let mut sockets = state.sockets.subscribe();
    Ok(Part {
        router: routes().with_state(state.clone()),
        state,
        stop: Box::new(move || {
            Box::pin(async move {
                let none_open = sockets.wait_for(|open| *open == 0);
                // Err: every socket and the server are gone already.
                let _ = tokio::time::timeout(SOCKETS_GRACE, none_open).await;
            })
        }),
    })
}

fn routes() -> Router<MachinesState> {
    Router::new()
        .merge(hub::routes())
        .merge(messages::mail::routes())
        .merge(events::routes())
        .merge(devices::routes())
        .merge(push::api::routes())
        .merge(machines::api::routes())
        .merge(machines::forward::routes())
        .merge(launches::routes())
        .merge(messages::requests::routes())
        .merge(service_tools::routes())
        .merge(update_api::routes())
}
