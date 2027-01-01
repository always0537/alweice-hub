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
use hub_base::store::{Migration, hub_id};
use hub_base::{Part, PartEnv};
use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::watch;

use machines::Machines;
use machines::datalink::DataLinks;
use machines::probes::Probes;
use machines::relay::Relay;
use messages::requests::REQUEST_WAIT;
use messages::{MAIL_WAIT, Messages};
use push::Push;
use relays::Relays;
use self_update::Updater;
use service_tools::ServiceTools;
use update_api::Updates;

pub use hooks::Hooks;
pub use machines::paths::rules;
pub use state::MachinesState;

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
    Migration {
        number: 40,
        sql: include_str!("../migrations/0040_service_lists.sql"),
    },
    Migration {
        number: 41,
        sql: include_str!("../migrations/0041_machine_updates.sql"),
    },
    Migration {
        number: 42,
        sql: include_str!("../migrations/0042_terminals.sql"),
    },
    Migration {
        number: 46,
        sql: include_str!("../migrations/0046_machine_connect_script.sql"),
    },
];

pub struct Deps {
    pub rules: PathRules,
    pub updater: Arc<dyn Updater>,
    pub browsers: watch::Sender<usize>,
}

const SOCKETS_GRACE: Duration = Duration::from_secs(2);

pub async fn assemble(
    env: &PartEnv,
    deps: Deps,
    hooks: Hooks,
) -> Result<Part<MachinesState>, String> {
    let config = &env.config;
    let hub_id = env.db.call(|conn| hub_id(conn)).await?;
    let relays = Relays::new(deps.browsers.clone(), hooks.relay_grace());
    let services = Arc::new(ServiceTools::new(env.log.clone()));
    services.take_back(&env.db).await;
    let messages = Arc::new(Messages::new(
        env.log.clone(),
        relays.clone(),
        services.clone(),
        MAIL_WAIT,
        REQUEST_WAIT,
    ));
    let push = Arc::new(Push::new(
        env.db.clone(),
        env.log.clone(),
        env.clock.clone(),
    ));
    let script_variables = Arc::default();
    let machines = {
        let rows = machines::load(&env.db).await?;
        let followed = machines::load_followed(&env.db).await?;
        let connect_scripts = machines::load_scripts(&env.db).await?;
        let search_path = config.search_path.clone();
        let runs_here = machines::RunsHere {
            search_path: search_path.or_else(|| std::env::var_os("PATH")),
            variables: Arc::clone(&script_variables),
        };
        let ssh = hooks.ssh(config.data_dir.clone(), config.askpass_exe.clone());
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
                clock: env.clock.clone(),
                followed,
                update_ended: push::updates::told_by(push.clone()),
                publish: Arc::new(move |kind: &str, data: serde_json::Value| {
                    if let Some(bus) = bus.upgrade() {
                        bus.publish(kind, None, data);
                    }
                }),
                start_wait: hooks.remote_start_wait(),
                data_links: true,
                releases: Some(deps.updater.clone()),
                connect_scripts,
                script_runner: Arc::new(runs_here),
            },
        ))
    };
    messages.set_machines((*machines).clone());
    let (remote_tx, remote_notices) = unbounded_channel();
    let relay = Relay::start(
        (*machines).clone(),
        Arc::downgrade(&env.bus),
        remote_tx,
        messages.clone(),
        deps.browsers.subscribe(),
        env.hooks.events_capacity().unwrap_or(bus::DEFAULT_CAPACITY),
    );
    let plan = update_api::read_plan(&config.data_dir, &env.log);
    let updates = Arc::new(Updates::new(plan.clone()));
    let self_update = update_api::self_update(
        deps.updater,
        machines.clone(),
        updates.clone(),
        &config.data_dir,
    );
    let datalinks = DataLinks::new((*machines).clone(), env.hooks.version().to_string());
    let state = MachinesState {
        hub_id: hub_id.ok_or("This Hub has no id.")?,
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
        on_behalf: Arc::default(),
        notice_gate: Arc::default(),
        machines,
        script_variables,
        datalinks,
        relay,
        probes: Arc::new(Probes::new(env.clock.clone())),
        add_jobs: Arc::default(),
        self_update,
        updates,
        plan,
    };
    let mut sockets = state.sockets.subscribe();
    Ok(Part {
        router: routes().with_state(state.clone()),
        state,
        stop: Box::new(move || {
            Box::pin(async move {
                let none_open = sockets.wait_for(|open| *open == 0);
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
