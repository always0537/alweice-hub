// The plugins of the agents on one machine (PRD-53): the core's calls, and a reading of them kept
// up to date for as long as something shows it. What is installed or changed is a job of the
// core; its events say only that something changed. Reading everything runs a CLI of every
// agent and takes seconds, so while jobs go on only they are read, and the rest once one ended
// (ADR-53-3).
import { reactive } from 'vue'
import { ApiError, type MachineId, request, SLOW_TIMEOUT_MS } from './api'
import { onAgentEvent, onMachineResync, onResync } from './events'
import { timeoutOf } from './files/api'
import { machineOf } from './machines'
import { texts } from './texts'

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

/** A plugin in one agent. */
export type PluginState =
  | 'on'
  | 'off'
  | 'outside_on'
  | 'outside_off'
  /** This Hub's, but not in its store any more. */
  | 'leftover'
  | 'cant_use'
  | 'unavailable'
  | 'unknown'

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
  agents: { id: string; state: PluginState }[]
}

export interface OutsidePlugin {
  /** The agent's id. */
  agent: string
  name: string
  marketplace: string | null
  version: string | null
  enabled: boolean
}

export interface PluginJob {
  id: string
  kind: 'add_marketplace' | 'refresh' | 'install' | 'turn_on' | 'turn_off' | 'remove'
  plugin: string | null
  /** The marketplace's id. */
  marketplace: string | null
  /** The agent's id: only of `turn_on` and `turn_off`. */
  agent: string | null
  /** Only of `add_marketplace`. */
  url: string | null
  state: 'waiting' | 'running' | 'failed'
  /** Only while `running`. */
  step: 'downloading' | 'installing' | 'removing' | 'changing' | null
  error: { code: string; message: string } | null
  failures: { agent: string; message: string }[]
}

export interface PluginList {
  /** Whether the machine has Git. */
  git: boolean
  agents: PluginAgent[]
  marketplaces: Marketplace[]
  plugins: Plugin[]
  outside: OutsidePlugin[]
  jobs: PluginJob[]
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

export async function listPlugins(m: MachineId): Promise<PluginList> {
  const res = await request('GET', at(), undefined, SLOW_TIMEOUT_MS, {
    machine: m,
    quiet: true,
    apiErrors: true,
  })
  return (await res.json()) as PluginList
}

export async function listPluginJobs(m: MachineId): Promise<PluginJob[]> {
  const res = await request('GET', at('jobs'), undefined, timeoutOf(m), {
    machine: m,
    quiet: true,
    apiErrors: true,
  })
  return ((await res.json()) as { jobs: PluginJob[] }).jobs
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

/** Slow, as is switching: the core asks the agents before it answers. */
export const installPlugin = (m: MachineId, marketplace: string, plugin: string) =>
  start(m, 'POST', at('installed'), { marketplace, plugin }, SLOW_TIMEOUT_MS)

export const switchPlugin = (m: MachineId, plugin: string, agent: string, on: boolean) =>
  start(m, 'PUT', at('installed', plugin, 'agents', agent), { on }, SLOW_TIMEOUT_MS)

/** Removes it from every agent. */
export const removePlugin = (m: MachineId, plugin: string) =>
  start(m, 'DELETE', at('installed', plugin))

export interface PluginsRead {
  /** `null` until read. Kept while it is read again, also when that fails. */
  list: PluginList | null
  /** Newer than `list.jobs`. */
  jobs: PluginJob[]
  /** Why there is no list. */
  error: string | null
  /** The machine's Hub does not know the plugin routes. */
  outdated: boolean
}

export type PluginsFollowed = ReturnType<typeof followPlugins>

/** Reads the plugins of machine `m` and keeps them up to date until `stop`. */
export function followPlugins(m: MachineId) {
  const state = reactive<PluginsRead>({ list: null, jobs: [], error: null, outdated: false })
  let wanted: 'jobs' | 'all' | null = null
  let reading: Promise<void> | null = null
  let stopped = false
  /** How many readings of everything have begun. */
  let wholes = 0
  /** Jobs that ended, still in `state.jobs` until what they changed is read. */
  let ended = new Set<string>()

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
      if (what === 'all') await readAll()
      else await readJobs()
    }
    reading = null
  }

  async function readAll() {
    wholes++
    try {
      const list = await listPlugins(m)
      if (stopped) return
      state.list = list
      state.error = null
      state.outdated = false
      // One that ended while this was read may not be in the list yet; it is read again then.
      if (wanted === 'all') {
        keepEnded(list.jobs)
        return
      }
      state.jobs = list.jobs
    } catch (e) {
      if (stopped) return
      state.jobs = state.jobs.filter((job) => !ended.has(job.id))
      // Whether the rest still go on is not known either. This comes to an end: a job found to
      // have ended is let go of above when everything fails to be read once more.
      if (state.jobs.some((job) => job.state !== 'failed')) wanted ??= 'jobs'
      if (state.list === null) {
        state.outdated = m !== 'local' && e instanceof ApiError && e.code === 'NOT_FOUND'
        state.error = e instanceof ApiError ? e.message : texts.unreachable
      }
    }
    ended = new Set()
  }

  async function readJobs() {
    let jobs: PluginJob[]
    try {
      jobs = await listPluginJobs(m)
    } catch {
      return
    }
    if (stopped) return
    keepEnded(jobs)
    if (ended.size > 0) wanted = 'all'
  }

  /**
   * Takes `jobs`, but keeps those no longer among them, which have worked, until the list says so
   * too: their rows would offer Install again for a moment.
   */
  function keepEnded(jobs: PluginJob[]) {
    const gone = state.jobs.filter(
      (old) => old.state !== 'failed' && !jobs.some((job) => job.id === old.id),
    )
    ended = new Set(gone.map((job) => job.id))
    state.jobs = [...jobs, ...gone]
  }

  /** Shows the job `id`, just started; its event can have come before its answer. */
  async function started(id: string) {
    const before = wholes
    await read('jobs')
    const isOver = !state.jobs.some((job) => job.id === id)
    if (isOver && wholes === before) await read('all')
  }

  /** Reads from the beginning, after an error. */
  function retry() {
    state.error = null
    return read('all')
  }

  const stops = [
    onAgentEvent((e) => {
      if (e.type !== 'plugins.changed' || e.machine !== m) return
      void read(e.data?.done === true ? 'all' : 'jobs')
    }),
    onResync(() => {
      if (m === 'local') void read('all')
    }),
    onMachineResync((id) => {
      if (id === m) void read('all')
    }),
  ]
  function stop() {
    stopped = true
    for (const end of stops) end()
  }

  void read('all')
  return { state, read, started, retry, stop }
}
