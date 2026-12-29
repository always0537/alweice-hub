// The plugins of one machine (PRD-53, PRD-64): the core's calls, and a reading kept up to date for as
// long as something shows it. What the Hub has it says at once; what an agent has beside that only the
// agent can say, which runs its CLI and takes seconds. What is installed or changed is a job of the
// core; its events say only that something changed, so while jobs go on only they are read, and the
// rest once one ended (ADR-53-3).
import { reactive } from 'vue'
import { ApiError, type MachineId, request, SLOW_TIMEOUT_MS } from './api'
import { onAgentEvent, onMachineResync, onResync } from './events'
import { timeoutOf } from './files/api'
import { machineOf } from './machines'
import { texts } from './texts'

/** The agent of a conversation, which was asked (projectPlugins.ts). */
export interface PluginAgent {
  id: string
  name: string
  available: boolean
  /** Why it is not available. */
  reason: string | null
  /** Why its plugins could not be read. */
  error: string | null
}

export interface Marketplace {
  id: string
  name: string
  url: string
  refreshedAt: string
  error: string | null
  /** Whether the Hub checks it by itself. An older Hub does not say. */
  autoUpdate?: boolean
}

/** Whether a plugin can be installed, or the first reason why not. */
export type Installable =
  | 'yes'
  /** Kept in another repository and not downloaded yet: also an installed one, after a refresh. */
  | 'unchecked'
  | 'extras'
  | 'settings'
  | 'dependencies'
  | 'empty'
  | 'source'
  | 'unreadable'
  | 'same_name'

/** What the marketplace has in place of an installed plugin. */
export interface PluginUpdate {
  version: string | null
  /** Why it cannot be installed. */
  blocked: Installable | null
  extras: string[]
  /** How many MCP servers it has that the installed one does not. */
  addsMcpServers: number
}

/** An agent as the Hub knows it, without asking it. */
export interface HubAgent {
  id: string
  name: string
  kind: string
  kindName: string
  available: boolean
  /** Why it is not available. */
  reason: string | null
}

/** How a plugin is to be in an agent. */
export type PluginState =
  | 'on'
  | 'off'
  /** The agent would not load one of its MCP servers. */
  | 'cant_use'
  | 'unavailable'
  /** Nothing is set yet, or the plugin is not installed. */
  | 'unknown'

export interface AgentPlugin {
  id: string
  state: PluginState
  /** Something is left to be done there, and no job is about to do it. */
  pending: { error: string | null } | null
}

/** A plugin as the Hub has it (PRD-64). */
export interface Plugin {
  /** Its marketplace's id. */
  marketplace: string
  name: string
  description: string | null
  version: string | null
  /** This and the two below are `null` when nobody has looked into the plugin. */
  skills: number | null
  mcpServers: number | null
  claudeOnlyText: boolean | null
  install: Installable
  extras: string[]
  installed: boolean
  /** The user removed it, and it is not gone from every agent yet. `error`: why, the last time. */
  removing: { error: string | null } | null
  update: PluginUpdate | null
  /** Why nobody could look for a newer one, where it is kept outside the marketplace. */
  updateError: string | null
  /** Whether it updates itself; `null` when it is not installed. An older Hub does not say. */
  autoUpdate?: boolean | null
  /** Why the last update that nobody asked for did not work. An older Hub does not say. */
  autoError?: { code: string; message: string } | null
  agents: AgentPlugin[]
}

/** Why a plugin of an agent cannot be moved to the Hub. A newer Hub can have others. */
export type MoveBlocked =
  | Exclude<Installable, 'yes' | 'unchecked'>
  | 'leftover'
  | 'other_hub'
  | 'unknown_source'
  | 'no_marketplace'
  | 'not_offered'
  | 'cant_use'
  // Only of a project's own.
  | 'tracked'
  | 'agent_folder'
  | 'own_copy'
  | 'link'
  | 'project_unreadable'
  | 'busy'
  | 'missing'
  | 'account_folder'
  | 'failed'

/** What moving a plugin takes, and what to say of it before. */
export interface OutsideMove {
  /** The marketplace's id. */
  marketplace: string
  plugin: string
  /** What the agent would have then; `null` when nobody knows. */
  version: string | null
  /** Nobody has looked into the plugin yet. */
  unchecked: boolean
  /** The user's copy has saved data, which the Hub's does not get. */
  savedData: boolean
  /** The agent does not say where its copy came from. */
  unknownSource: boolean
  /** The agent has the Hub's copy too. */
  alsoHub: boolean
  /** The marketplace of another copy, which stays. */
  stays: string | null
  /** The ids of the agents that get it too. Nobody asked them: one may have a copy of its own. */
  others: string[]
}

/** A plugin in an agent that is not the Hub's. */
export interface FoundPlugin {
  name: string
  /** `null` when the agent does not say. */
  marketplace: string | null
  version: string | null
  enabled: boolean
  /** `leftover`: this Hub's, but no longer in its store. */
  kind: 'own' | 'other_hub' | 'leftover'
  /** It is there only for the project that was asked about. */
  project: boolean
  /** Either this or `blocked` is set. */
  move: OutsideMove | null
  blocked: MoveBlocked | null
  extras: string[]
}

export interface AgentOutside {
  /** Why the agent's plugins could not be read. */
  error: string | null
  plugins: FoundPlugin[]
}

export interface PluginJob {
  id: string
  kind:
    | 'add_marketplace'
    | 'refresh'
    | 'install'
    | 'update'
    | 'move'
    | 'settle'
    | 'turn_on'
    | 'turn_off'
    | 'remove'
  plugin: string | null
  /** The marketplace's id. */
  marketplace: string | null
  /** The agent's id: only of `turn_on`, `turn_off` and `settle`. */
  agent: string | null
  /** The key of the project whose own plugin a `move` is about. An older Hub does not say. */
  project?: string | null
  /** Only of `add_marketplace`. */
  url: string | null
  state: 'waiting' | 'running' | 'failed'
  /** Only while `running`. */
  step: 'downloading' | 'installing' | 'updating' | 'moving' | 'removing' | 'changing' | null
  error: { code: string; message: string } | null
  failures: { agent: string; message: string }[]
}

export const isTurn = ({ kind }: PluginJob) => kind === 'turn_on' || kind === 'turn_off'

/** A marketplace that is being checked for newer plugins, or could not be. */
export interface MarketplaceCheck {
  /** Its id. */
  marketplace: string
  checking: boolean
  /** Why the last check failed. */
  error: string | null
}

export interface PluginProgress {
  jobs: PluginJob[]
  /** An older Hub does not say. */
  checks?: MarketplaceCheck[]
}

/** A project with conversations, and how it differs from what the agents have for all of them. */
export interface PluginProject {
  /** Says nothing by itself: it is only sent back. */
  key: string
  name: string
  root: string
  /** By the kind of the agents, then by the plugin's name; not there: as for all projects. */
  set: Record<string, Record<string, boolean>>
  /** By the kind: codes for why its CLI, started there by itself, can do otherwise. */
  problems: Record<string, string[]>
}

export interface HubList extends PluginProgress {
  /** Whether the machine has Git. */
  git: boolean
  agents: HubAgent[]
  marketplaces: Marketplace[]
  plugins: Plugin[]
  /** An older Hub does not say. */
  projects?: PluginProject[]
}

export type PluginsSupport = 'ok' | 'offline' | 'incompatible' | 'outdated'

/**
 * Whether machine `m`'s plugins can be read now: not while it is not connected, nor when its Hub
 * has another API (`incompatible`) or not the routes that come with `feature` (`outdated`).
 */
export function pluginsSupport(m: MachineId, feature = 'plugins'): PluginsSupport {
  if (m === 'local') return 'ok'
  const machine = machineOf(m)
  if (machine === null || machine.state !== 'connected') return 'offline'
  if (!machine.compatible) return 'incompatible'
  return machine.features?.includes(feature) ? 'ok' : 'outdated'
}

const at = (...parts: string[]) => ['/api/plugins', ...parts.map(encodeURIComponent)].join('/')

/** What the Hub itself knows: it asks no agent. */
export async function listHubPlugins(m: MachineId): Promise<HubList> {
  const res = await request('GET', at('hub'), undefined, timeoutOf(m), {
    machine: m,
    quiet: true,
    apiErrors: true,
  })
  return (await res.json()) as HubList
}

/** Slow: the core runs the agent's CLI. `project`: the key of one, to hear of its own ones too. */
export async function listOutside(
  m: MachineId,
  agent: string,
  project: string | null = null,
): Promise<AgentOutside> {
  const query = project === null ? '' : `?project=${encodeURIComponent(project)}`
  const res = await request('GET', at('outside', agent) + query, undefined, SLOW_TIMEOUT_MS, {
    machine: m,
    quiet: true,
    apiErrors: true,
  })
  return (await res.json()) as AgentOutside
}

export async function listPluginJobs(m: MachineId): Promise<PluginProgress> {
  const res = await request('GET', at('jobs'), undefined, timeoutOf(m), {
    machine: m,
    quiet: true,
    apiErrors: true,
  })
  return (await res.json()) as PluginProgress
}

/**
 * Asks the core to look for newer plugins in the background: `checks` says how that goes.
 */
export async function checkPlugins(m: MachineId): Promise<void> {
  await request('POST', at('check'), {}, timeoutOf(m), { machine: m, quiet: true, apiErrors: true })
}

/** One change; the id of the job that does it. */
async function start(
  m: MachineId,
  method: string,
  path: string,
  body?: unknown,
  timeoutMs = timeoutOf(m),
): Promise<string> {
  const res = await request(method, path, body, timeoutMs, { machine: m, apiErrors: true })
  return ((await res.json()) as { job: string }).job
}

export const addMarketplace = (m: MachineId, url: string) =>
  start(m, 'POST', at('marketplaces'), { url })

export const refreshMarketplace = (m: MachineId, id: string) =>
  start(m, 'POST', at('marketplaces', id, 'refresh'), {})

/** Not a job: done once it answers. */
export async function removeMarketplace(m: MachineId, id: string): Promise<void> {
  const path = at('marketplaces', id)
  await request('DELETE', path, undefined, timeoutOf(m), { machine: m, apiErrors: true })
}

/** Not a job, as the one below: it is set once this answers. */
export async function setMarketplaceAutoUpdate(
  m: MachineId,
  id: string,
  on: boolean,
): Promise<void> {
  const path = at('marketplaces', id, 'auto-update')
  await request('PUT', path, { on }, timeoutOf(m), { machine: m, apiErrors: true })
}

export async function setPluginAutoUpdate(
  m: MachineId,
  plugin: string,
  on: boolean,
): Promise<void> {
  const path = at('installed', plugin, 'auto-update')
  await request('PUT', path, { on }, timeoutOf(m), { machine: m, apiErrors: true })
}

/** Slow: the core asks the agents before it answers. */
export const installPlugin = (m: MachineId, marketplace: string, plugin: string) =>
  start(m, 'POST', at('installed'), { marketplace, plugin }, SLOW_TIMEOUT_MS)

export const switchPlugin = (m: MachineId, plugin: string, agent: string, on: boolean) =>
  start(m, 'PUT', at('installed', plugin, 'agents', agent), { on }, SLOW_TIMEOUT_MS)

/** Updates it in every agent. */
export const updatePlugin = (m: MachineId, plugin: string) =>
  start(m, 'POST', at('installed', plugin, 'update'), {}, SLOW_TIMEOUT_MS)

/** Brings one agent to what the Hub has of it. */
export const settlePlugin = (m: MachineId, plugin: string, agent: string) =>
  start(m, 'POST', at('installed', plugin, 'agents', agent, 'settle'), {}, SLOW_TIMEOUT_MS)

/**
 * Puts the Hub's copy in the place of the user's own in `agents` (their ids). `project`: the key of
 * the one whose own it is, in the only one of `agents`.
 */
export const movePlugin = (
  m: MachineId,
  marketplace: string,
  plugin: string,
  agents: string[],
  project: string | null = null,
) =>
  start(
    m,
    'POST',
    at('move'),
    { marketplace, plugin, agents, ...(project === null ? {} : { project }) },
    SLOW_TIMEOUT_MS,
  )

/** A plugin in all agents of one kind, in one project. */
export interface ProjectSwitch {
  /** The project's key. */
  project: string
  kind: string
  plugin: string
}

/**
 * `on`: `null` goes back to what is set for all projects. Not a job: it is set once this answers,
 * and `problems` says what kept it from the files of the project.
 */
export async function setProjectSwitch(
  m: MachineId,
  { project, kind, plugin }: ProjectSwitch,
  on: boolean | null,
): Promise<{ set: boolean | null; problems: string[] }> {
  const body = { project, kind, plugin, on }
  const res = await request('PUT', at('project'), body, SLOW_TIMEOUT_MS, {
    machine: m,
    apiErrors: true,
  })
  return (await res.json()) as { set: boolean | null; problems: string[] }
}

/** Removes it from every agent. */
export const removePlugin = (m: MachineId, plugin: string) =>
  start(m, 'DELETE', at('installed', plugin))

export interface OutsideRead {
  isAsking: boolean
  /** `null` until the agent has answered. Kept while it is asked again. */
  read: AgentOutside | null
  /** Moves that worked and that `read` does not show yet. */
  moved: PluginJob[]
  /** `read` is from before the project was chosen: the project's own plugins are not in it. */
  isPartial?: boolean
}

export interface PluginsRead {
  /** `null` until read. Kept while it is read again, also when that fails. */
  list: HubList | null
  /** Newer than `list.jobs`. */
  jobs: PluginJob[]
  /** The ids of those that worked, kept in `jobs` until what they changed is read. */
  ended: string[]
  /** Which reading of the list `list` is: they are numbered as they begin. */
  shown: number
  /** Newer than `list.checks`. */
  checks: MarketplaceCheck[]
  /** Why there is no list. */
  error: string | null
  /** The machine's Hub does not know the plugin routes. */
  outdated: boolean
  /** By the agent's id: those that are available. */
  outside: Map<string, OutsideRead>
  /** The key of the project the page is about, one of `list.projects`; `null`: all of them. */
  project: string | null
}

/** What can change the plugins an agent has that are not the Hub's. Switching the Hub's does not. */
const CHANGES_OUTSIDE = new Set<PluginJob['kind']>([
  'install',
  'update',
  'move',
  'settle',
  'remove',
])

export type PluginsFollowed = ReturnType<typeof followPlugins>

/**
 * Reads the Hub's plugins of machine `m`, and then what each agent has beside them, and keeps both
 * up to date until `stop`. The agents answer each in its own time. Asking one can make the core say
 * that something changed, so that alone is no reason to ask again: only a job that is over is.
 */
export function followPlugins(m: MachineId) {
  const state = reactive<PluginsRead>({
    list: null,
    jobs: [],
    ended: [],
    shown: 0,
    checks: [],
    error: null,
    outdated: false,
    outside: new Map(),
    project: null,
  })
  let wanted: 'jobs' | 'all' | null = null
  /** Reads the jobs before the list, which can take longer. */
  let jobsFirst = false
  let reading: Promise<void> | null = null
  let stopped = false
  /** How many readings of the list have begun. */
  let wholes = 0
  /** The jobs as the core said them last. */
  let known: PluginJob[] | null = null
  /** The agents are to be asked once the list is read. */
  let isOutsideOld = true
  /** The last question to each agent, by its id: the answers to earlier ones are dropped. */
  const asks = new Map<string, Promise<void>>()

  /** Resolves once a reading that began after this call is in `state`. */
  function read(what: 'jobs' | 'all'): Promise<void> {
    if (stopped) return Promise.resolve()
    if (wanted !== 'all') wanted = what
    reading ??= readWanted()
    return reading
  }

  async function readWanted() {
    while (wanted !== null && !stopped) {
      const what = wanted
      wanted = null
      if (what === 'jobs' || jobsFirst) {
        jobsFirst = false
        await readJobs()
        if (what === 'all') wanted = 'all'
      } else {
        await readList()
        if (!stopped) askOutside()
      }
    }
    reading = null
  }

  async function readList() {
    const number = ++wholes
    try {
      const list = await listHubPlugins(m)
      if (stopped) return
      state.list = list
      state.shown = number
      state.checks = list.checks ?? []
      state.error = null
      state.outdated = false
      const isThere = list.projects?.some(({ key }) => key === state.project)
      if (state.project !== null && !isThere) takeProject(null)
      look(list.jobs)
      // One that ended while this was read may not be in the list yet; it is read again then.
      if (wanted === 'all') {
        keepEnded(list.jobs)
        return
      }
      state.jobs = list.jobs
    } catch (e) {
      if (stopped) return
      state.jobs = state.jobs.filter((job) => !state.ended.includes(job.id))
      // Whether the rest still go on is not known either. This comes to an end: a job found to
      // have ended is let go of above when the list fails to be read once more, and what the
      // checks do is read with the jobs.
      const isGoingOn =
        state.jobs.some((job) => job.state !== 'failed') ||
        state.checks.some((check) => check.checking)
      if (isGoingOn) wanted ??= 'jobs'
      if (state.list === null) {
        state.outdated = m !== 'local' && e instanceof ApiError && e.code === 'NOT_FOUND'
        state.error = reasonOf(e)
      }
    }
    state.ended = []
  }

  async function readJobs() {
    let progress: PluginProgress
    try {
      progress = await listPluginJobs(m)
    } catch {
      return
    }
    if (stopped) return
    state.checks = progress.checks ?? []
    look(progress.jobs)
    keepEnded(progress.jobs)
    if (state.ended.length > 0) wanted = 'all'
  }

  /** Finds the jobs that are over since the last time. */
  function look(jobs: PluginJob[]) {
    const before = known
    known = jobs
    if (before === null) return
    const worked = before.filter(
      (old) => old.state !== 'failed' && !jobs.some((job) => job.id === old.id),
    )
    const failed = jobs.filter(
      (job) =>
        job.state === 'failed' &&
        !before.some((old) => old.id === job.id && old.state === 'failed'),
    )
    if ([...worked, ...failed].some((job) => CHANGES_OUTSIDE.has(job.kind))) isOutsideOld = true
    const moved = worked.filter((job) => job.kind === 'move')
    if (moved.length === 0) return
    for (const one of state.outside.values()) one.moved = [...one.moved, ...moved]
  }

  /**
   * Takes `jobs`, but keeps those no longer among them, which have worked, until the list says so
   * too: their rows would offer Install again for a moment.
   */
  function keepEnded(jobs: PluginJob[]) {
    const gone = state.jobs.filter(
      (old) => old.state !== 'failed' && !jobs.some((job) => job.id === old.id),
    )
    state.ended = gone.map((job) => job.id)
    state.jobs = [...jobs, ...gone]
  }

  function takeProject(project: string | null) {
    state.project = project
    isOutsideOld = true
    for (const one of state.outside.values()) {
      one.isPartial = project !== null
      if (one.read) one.read.plugins = one.read.plugins.filter((found) => !found.project)
    }
  }

  /** Makes the page about the project with this key, or with `null` about all of them. */
  function choose(project: string | null) {
    if (project === state.project) return
    takeProject(project)
    askOutside()
  }

  /** Asks the agents that can be asked: all of them, or only those that never were. */
  function askOutside() {
    if (state.list === null) return
    const agents = state.list.agents.filter((agent) => agent.available).map(({ id }) => id)
    for (const id of [...state.outside.keys()]) {
      if (agents.includes(id)) continue
      state.outside.delete(id)
      asks.delete(id)
    }
    const isAll = isOutsideOld
    isOutsideOld = false
    for (const id of agents) if (isAll || !state.outside.has(id)) void readOutside(id)
  }

  /** Asks one agent; resolves once it has answered, or a later question took this one's place. */
  function readOutside(agent: string): Promise<void> {
    if (stopped) return Promise.resolve()
    if (!state.outside.has(agent)) {
      state.outside.set(agent, { isAsking: true, read: null, moved: [] })
    }
    const one = state.outside.get(agent)!
    one.isAsking = true
    const shownThen = one.moved
    const { project } = state
    const ask: Promise<void> = listOutside(m, agent, project)
      .catch(async (e): Promise<AgentOutside> => {
        const isGone = project !== null && e instanceof ApiError && e.code === 'NOT_FOUND'
        // Without the project the list begins another question, which takes this one's place.
        if (isGone && project === state.project) await read('all')
        return { error: reasonOf(e), plugins: [] }
      })
      .then((answer) => {
        if (stopped || asks.get(agent) !== ask || state.project !== project) return
        one.read = answer
        one.moved = one.moved.filter((job) => !shownThen.some(({ id }) => id === job.id))
        one.isAsking = false
        one.isPartial = false
      })
    asks.set(agent, ask)
    return ask
  }

  /** Resolves once the agent has answered the last question it was asked. */
  async function outsideRead(agent: string) {
    for (let ask = asks.get(agent); ask !== undefined; ) {
      await ask
      const last = asks.get(agent)
      if (last === ask) return
      ask = last
    }
  }

  /** Shows the job `id`, just started; its event can have come before its answer. */
  async function started(id: string, kind: PluginJob['kind']) {
    const before = wholes
    await read('jobs')
    if (state.jobs.some((job) => job.id === id)) return
    // Over before anybody saw it.
    if (CHANGES_OUTSIDE.has(kind)) isOutsideOld = true
    if (wholes === before || isOutsideOld) await read('all')
  }

  /** Reads from the beginning, after an error. */
  function retry() {
    state.error = null
    return read('all')
  }

  /** Something may have been missed. */
  function readAgain() {
    isOutsideOld = true
    void read('all')
  }

  const stops = [
    onAgentEvent((e) => {
      if (e.type !== 'plugins.changed' || e.machine !== m) return
      const isDone = e.data?.done === true
      // A switch only waits to hear that its job is over: it shows already what that did.
      if (isDone) jobsFirst = state.jobs.some((job) => isTurn(job) && job.state !== 'failed')
      void read(isDone ? 'all' : 'jobs')
    }),
    onResync(() => {
      if (m === 'local') readAgain()
    }),
    onMachineResync((id) => {
      if (id === m) readAgain()
    }),
  ]
  function stop() {
    stopped = true
    for (const end of stops) end()
  }

  void read('all')
  return {
    state,
    read,
    choose,
    readOutside,
    outsideRead,
    started,
    retry,
    stop,
    /** The number of the next reading of the list to begin. */
    nextReading: () => wholes + 1,
  }
}

const reasonOf = (e: unknown) => (e instanceof ApiError ? e.message : texts.unreachable)
