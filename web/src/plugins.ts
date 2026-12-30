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
  reason: string | null
  error: string | null
}

export interface Marketplace {
  id: string
  name: string
  url: string
  refreshedAt: string
  error: string | null
  autoUpdate?: boolean
}

export type Installable =
  | 'yes'
  | 'unchecked'
  | 'extras'
  | 'settings'
  | 'dependencies'
  | 'empty'
  | 'source'
  | 'unreadable'
  | 'same_name'

export interface PluginUpdate {
  version: string | null
  blocked: Installable | null
  extras: string[]
  addsMcpServers: number
}

export interface HubAgent {
  id: string
  name: string
  kind: string
  kindName: string
  available: boolean
  reason: string | null
}

export type PluginState =
  | 'on'
  | 'off'
  | 'cant_use'
  | 'unavailable'
  | 'unknown'

export interface AgentPlugin {
  id: string
  state: PluginState
  pending: { error: string | null } | null
}

export interface Plugin {
  marketplace: string
  name: string
  description: string | null
  version: string | null
  skills: number | null
  mcpServers: number | null
  claudeOnlyText: boolean | null
  install: Installable
  extras: string[]
  installed: boolean
  removing: { error: string | null } | null
  update: PluginUpdate | null
  updateError: string | null
  autoUpdate?: boolean | null
  autoError?: { code: string; message: string } | null
  agents: AgentPlugin[]
}

export type MoveBlocked =
  | Exclude<Installable, 'yes' | 'unchecked'>
  | 'leftover'
  | 'other_hub'
  | 'unknown_source'
  | 'no_marketplace'
  | 'not_offered'
  | 'cant_use'
  | 'tracked'
  | 'agent_folder'
  | 'own_copy'
  | 'link'
  | 'project_unreadable'
  | 'busy'
  | 'missing'
  | 'account_folder'
  | 'failed'

export interface OutsideMove {
  marketplace: string
  plugin: string
  version: string | null
  unchecked: boolean
  savedData: boolean
  unknownSource: boolean
  alsoHub: boolean
  stays: string | null
  others: string[]
}

export interface FoundPlugin {
  name: string
  marketplace: string | null
  version: string | null
  enabled: boolean
  kind: 'own' | 'other_hub' | 'leftover'
  project: boolean
  move: OutsideMove | null
  blocked: MoveBlocked | null
  extras: string[]
}

export interface AgentOutside {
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
  marketplace: string | null
  agent: string | null
  project?: string | null
  url: string | null
  state: 'waiting' | 'running' | 'failed'
  step: 'downloading' | 'installing' | 'updating' | 'moving' | 'removing' | 'changing' | null
  error: { code: string; message: string } | null
  failures: { agent: string; message: string }[]
}

export const isTurn = ({ kind }: PluginJob) => kind === 'turn_on' || kind === 'turn_off'

export interface MarketplaceCheck {
  marketplace: string
  checking: boolean
  error: string | null
}

export interface PluginProgress {
  jobs: PluginJob[]
  checks?: MarketplaceCheck[]
}

export interface PluginProject {
  key: string
  name: string
  root: string
  set: Record<string, Record<string, boolean>>
  problems: Record<string, string[]>
}

export interface HubList extends PluginProgress {
  git: boolean
  agents: HubAgent[]
  marketplaces: Marketplace[]
  plugins: Plugin[]
  projects?: PluginProject[]
}

export type PluginsSupport = 'ok' | 'offline' | 'incompatible' | 'outdated'

export function pluginsSupport(m: MachineId, feature = 'plugins'): PluginsSupport {
  if (m === 'local') return 'ok'
  const machine = machineOf(m)
  if (machine === null || machine.state !== 'connected') return 'offline'
  if (!machine.compatible) return 'incompatible'
  return machine.features?.includes(feature) ? 'ok' : 'outdated'
}

const at = (...parts: string[]) => ['/api/plugins', ...parts.map(encodeURIComponent)].join('/')

export async function listHubPlugins(m: MachineId): Promise<HubList> {
  const res = await request('GET', at('hub'), undefined, timeoutOf(m), {
    machine: m,
    quiet: true,
    apiErrors: true,
  })
  return (await res.json()) as HubList
}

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

export async function checkPlugins(m: MachineId): Promise<void> {
  await request('POST', at('check'), {}, timeoutOf(m), { machine: m, quiet: true, apiErrors: true })
}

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

export async function removeMarketplace(m: MachineId, id: string): Promise<void> {
  const path = at('marketplaces', id)
  await request('DELETE', path, undefined, timeoutOf(m), { machine: m, apiErrors: true })
}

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

export const installPlugin = (m: MachineId, marketplace: string, plugin: string) =>
  start(m, 'POST', at('installed'), { marketplace, plugin }, SLOW_TIMEOUT_MS)

export const switchPlugin = (m: MachineId, plugin: string, agent: string, on: boolean) =>
  start(m, 'PUT', at('installed', plugin, 'agents', agent), { on }, SLOW_TIMEOUT_MS)

export const updatePlugin = (m: MachineId, plugin: string) =>
  start(m, 'POST', at('installed', plugin, 'update'), {}, SLOW_TIMEOUT_MS)

export const settlePlugin = (m: MachineId, plugin: string, agent: string) =>
  start(m, 'POST', at('installed', plugin, 'agents', agent, 'settle'), {}, SLOW_TIMEOUT_MS)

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

export interface ProjectSwitch {
  project: string
  kind: string
  plugin: string
}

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

export const removePlugin = (m: MachineId, plugin: string) =>
  start(m, 'DELETE', at('installed', plugin))

export interface OutsideRead {
  isAsking: boolean
  read: AgentOutside | null
  moved: PluginJob[]
  isPartial?: boolean
}

export interface PluginsRead {
  list: HubList | null
  jobs: PluginJob[]
  ended: string[]
  shown: number
  checks: MarketplaceCheck[]
  error: string | null
  outdated: boolean
  outside: Map<string, OutsideRead>
  project: string | null
}

const CHANGES_OUTSIDE = new Set<PluginJob['kind']>([
  'install',
  'update',
  'move',
  'settle',
  'remove',
])

export type PluginsFollowed = ReturnType<typeof followPlugins>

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
  let jobsFirst = false
  let reading: Promise<void> | null = null
  let stopped = false
  let wholes = 0
  let known: PluginJob[] | null = null
  let isOutsideOld = true
  const asks = new Map<string, Promise<void>>()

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
      if (wanted === 'all') {
        keepEnded(list.jobs)
        return
      }
      state.jobs = list.jobs
    } catch (e) {
      if (stopped) return
      state.jobs = state.jobs.filter((job) => !state.ended.includes(job.id))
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

  function choose(project: string | null) {
    if (project === state.project) return
    takeProject(project)
    askOutside()
  }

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

  async function outsideRead(agent: string) {
    for (let ask = asks.get(agent); ask !== undefined; ) {
      await ask
      const last = asks.get(agent)
      if (last === ask) return
      ask = last
    }
  }

  async function started(id: string, kind: PluginJob['kind']) {
    const before = wholes
    await read('jobs')
    if (state.jobs.some((job) => job.id === id)) return
    if (CHANGES_OUTSIDE.has(kind)) isOutsideOld = true
    if (wholes === before || isOutsideOld) await read('all')
  }

  function retry() {
    state.error = null
    return read('all')
  }

  function readAgain() {
    isOutsideOld = true
    void read('all')
  }

  const stops = [
    onAgentEvent((e) => {
      if (e.type !== 'plugins.changed' || e.machine !== m) return
      const isDone = e.data?.done === true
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
    nextReading: () => wholes + 1,
  }
}

const reasonOf = (e: unknown) => (e instanceof ApiError ? e.message : texts.unreachable)
