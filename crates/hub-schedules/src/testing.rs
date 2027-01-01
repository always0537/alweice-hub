use hub_base::PartEnv;
use hub_base::store::Migration;

use crate::Deps;

pub fn migrations() -> Vec<Migration> {
    [
        hub_base::store::MIGRATIONS,
        hub_machines::MIGRATIONS,
        hub_teams::MIGRATIONS,
        crate::MIGRATIONS,
    ]
    .concat()
}

impl Deps {
    pub async fn for_test(env: &PartEnv) -> Deps {
        let machines = hub_machines::Deps::for_test(env);
        let machines = hub_machines::assemble(env, machines, Default::default());
        let machines = machines.await.unwrap_or_else(|e| panic!("{e}")).state;
        let teams = hub_teams::Deps {
            machines: machines.clone(),
        };
        let teams = hub_teams::assemble(env, teams, Default::default());
        let teams = teams.await.unwrap_or_else(|e| panic!("{e}")).state;
        Deps { machines, teams }
    }
}
