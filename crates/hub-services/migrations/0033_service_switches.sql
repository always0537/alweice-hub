-- Where the user turned a service off or on (PRD-72). What is set for a project counts before what is
-- set for an agent; without either the service is on. The rows stay when the user signs out, and when
-- the agent or the project is gone.

-- service_agents: the agents a service is off for; one without a row has it.
--   service: the service's id.
--   machine: the id of the machine the agent is on.
--   agent:   the agent's id there.
CREATE TABLE service_agents (
    service TEXT NOT NULL,
    machine TEXT NOT NULL,
    agent   TEXT NOT NULL,
    PRIMARY KEY (service, machine, agent)
);

-- service_projects: whether a service is on in one project, for every agent of a kind.
--   service: the service's id.
--   machine: the id of the machine the project is on.
--   project: `folders::Project::key` there: the same for a repo and all its worktrees.
--   kind:    the kind of agent, as in `agents`.
--   is_on:   1 on, 0 off.
CREATE TABLE service_projects (
    service TEXT NOT NULL,
    machine TEXT NOT NULL,
    project TEXT NOT NULL,
    kind    TEXT NOT NULL,
    is_on   INTEGER NOT NULL,
    PRIMARY KEY (service, machine, project, kind)
);
