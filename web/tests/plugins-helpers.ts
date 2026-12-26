// What the tests of the plugins dialog (PRD-53, PRD-55) share: a hub the test changes as jobs would,
// and finding things in the dialog.
import { beforeEach } from 'vitest'
import type { MachineView } from '../src/api'
import type {
  Marketplace,
  MarketplaceCheck,
  OutsidePlugin,
  Plugin,
  PluginAgent,
  PluginJob,
} from '../src/plugins'
import { answer, calls, lastSocket, open, openSection, settle, state, useFakeCore, wrapper } from './harness'

export const LIST = 'GET /api/plugins'
export const JOBS = 'GET /api/plugins/jobs'
export const accepted = (job = 'J1') => ({ status: 202, body: { job } })

export const agent = (id: string, over: Partial<PluginAgent> = {}): PluginAgent => ({
  id,
  name: `agent-${id}`,
  available: true,
  reason: null,
  error: null,
  ...over,
})
export const market = (id: string, over: Partial<Marketplace> = {}): Marketplace => ({
  id,
  name: `market-${id}`,
  url: `https://git.test/${id}.git`,
  refreshedAt: '2026-12-24T15:00:00Z',
  error: null,
  ...over,
})
export const plugin = (name: string, over: Partial<Plugin> = {}): Plugin => ({
  marketplace: 'M1',
  name,
  description: null,
  version: '1.0.0',
  skills: 1,
  mcpServers: 0,
  claudeOnlyText: false,
  install: 'yes',
  extras: [],
  installed: false,
  agents: [{ id: 'A1', state: 'off' }],
  ...over,
})
export const installed = (name: string, over: Partial<Plugin> = {}) =>
  plugin(name, { installed: true, agents: [{ id: 'A1', state: 'on' }], ...over })
export const job = (over: Partial<PluginJob> = {}): PluginJob => ({
  id: 'J1',
  kind: 'install',
  plugin: null,
  marketplace: null,
  agent: null,
  url: null,
  state: 'running',
  step: null,
  error: null,
  failures: [],
  ...over,
})
export const failed = (code: string, message = '', over: Partial<PluginJob> = {}) =>
  job({ state: 'failed', error: { code, message }, ...over })

/** What the machine has, as `GET /api/plugins` says it; a test changes it as jobs would. */
export interface Hub {
  git: boolean
  agents: PluginAgent[]
  marketplaces: Marketplace[]
  plugins: Plugin[]
  outside: OutsidePlugin[]
  jobs: PluginJob[]
  checks: MarketplaceCheck[]
}
export let hub: Hub
const resetHub = () => {
  hub = {
    git: true,
    agents: [agent('A1')],
    marketplaces: [market('M1')],
    plugins: [],
    outside: [],
    jobs: [],
    checks: [],
  }
}

/** The fake core, with an empty hub before each test. */
export function usePlugins() {
  useFakeCore()
  beforeEach(resetHub)
}

export const listed = () => ({ status: 200, body: structuredClone(hub) })
export function answerHub() {
  answer(LIST, listed())
  const { jobs, checks } = structuredClone(hub)
  answer(JOBS, { status: 200, body: { jobs, checks } })
}

let seq = 0
/** This machine's next event. */
export async function event(type: string, data: unknown) {
  lastSocket().serverSend({ machine: 'local', seq: ++seq, type, session: null, data })
  await settle()
}
/** The hub is `over` now, and says so with an event. */
export async function change(done: boolean, over: Partial<Hub> = {}) {
  Object.assign(hub, over)
  answerHub()
  await event('plugins.changed', { done })
}

export const press = async (test: string) => {
  await wrapper.get(`[data-test=${test}]`).trigger('click')
  await settle()
}

/** Signed in on /, the events connected. */
export async function start() {
  seq = 0
  answer('GET /api/auth/state', state(true, true))
  await open('/')
  lastSocket().serverOpen()
  lastSocket().serverSend({ seq: 0, type: 'hello', session: null, data: { run: 'R' } })
  await settle()
}

/** The dialog open on `over`. */
export async function openPlugins(over: Partial<Hub> = {}) {
  Object.assign(hub, over)
  answerHub()
  await start()
  await openSection('plugins')
}

export const dialog = () => wrapper.get('[role=dialog]')
export const has = (test: string) => dialog().find(`[data-test=${test}]`).exists()
export const textOf = (test: string) => dialog().get(`[data-test=${test}]`).text()
export const row = (name: string) => dialog().get(`[data-test=plugin][data-name="${name}"]`)
export const rowNames = () => dialog().findAll('[data-test=plugin]').map((r) => r.attributes('data-name'))
/** The tabs: what is there already, and the rest. */
export type Side = 'installed' | 'not-installed'
export const tabOf = (side: Side) => dialog().get<HTMLElement>(`[data-test=plugins-tab-${side}]`)
export const panelOf = (side: Side) => dialog().get(`[data-test=plugins-panel-${side}]`)
export const goTo = (side: Side) => press(`plugins-tab-${side}`)
export const inRow = (name: string, test: string) =>
  row(name)
    .findAll(`[data-test=${test}]`)
    .map((n) => n.text())
export const install = (name: string) => row(name).find('[data-test=plugin-install]')
export const canInstall = (name: string) =>
  install(name).exists() && install(name).attributes('disabled') === undefined
export const marketRow = (id: string) => dialog().get(`[data-test=marketplace][data-id=${id}]`)
export const sent = (key: string) => calls.filter((c) => `${c.method} ${c.path}` === key)
/** What the user changed: a check, which opening the dialog asks for, is none. */
export const changes = () =>
  calls.filter(
    (c) =>
      c.method !== 'GET' &&
      c.path.startsWith('/api/plugins') &&
      c.path !== '/api/plugins/check',
  )

export const inside = async (name: string, test: string) => {
  await row(name).get(`[data-test=${test}]`).trigger('click')
  await settle()
}
/** An agent in the line of them. */
export const chipOf = (name: string, id: string) =>
  row(name).get(`[data-test=plugin-agent][data-id=${id}]`)
export const switchOf = (name: string, id: string) =>
  chipOf(name, id).get<HTMLButtonElement>('[role=switch]')
export const chipsIn = (name: string) =>
  row(name)
    .findAll('[data-test=plugin-agent]')
    .map((chip) => chip.text())
/** What is said of an agent under the line; empty when there is nothing. */
export const notesOf = (name: string, id: string) =>
  row(name).findAll(`[data-test=plugin-agent-notes][data-id=${id}] [data-test]`)
export const noteOf = (name: string, id: string, test: string) =>
  row(name).find<HTMLElement>(
    `[data-test=plugin-agent-notes][data-id=${id}] [data-test=${test}]`,
  )
/** Has the focus after what had it in the notes is gone. */
export const agentsIn = (name: string) => row(name).get('[data-test=plugin-agents]').element
export const isOff = (one: { attributes: (name: string) => string | undefined }) =>
  one.attributes('aria-disabled') === 'true'
export const switchesIn = (name: string) => row(name).findAll('[role=switch]')
export const two = [agent('A1'), agent('A2')]
export const states = (a: Plugin['agents'][0]['state'], b: Plugin['agents'][0]['state']) => [
  { id: 'A1', state: a },
  { id: 'A2', state: b },
]

export const machine = (id: string, over: Partial<MachineView> = {}): MachineView => ({
  id,
  name: `box-${id}`,
  target: `wc@${id}`,
  os: 'linux',
  state: 'connected',
  reason: null,
  actions: [],
  warnings: [],
  compatible: true,
  remoteVersion: '0.14.0',
  remoteApi: 1,
  features: ['files', 'plugins'],
  ...over,
})
export const remote = (id: string) => `/api/machines/${id}/api`
export const asked = (id: string) => calls.filter((c) => c.path.startsWith(`${remote(id)}/plugins`))

export async function openWith(...machines: MachineView[]) {
  answer('GET /api/machines', { status: 200, body: { machines, configHosts: [] } })
  for (const { id } of machines) {
    const sessions = { sessions: [], seq: 0, run: `R-${id}` }
    answer(`GET ${remote(id)}/sessions`, { status: 200, body: sessions })
    answer(`GET ${remote(id)}/agents`, { status: 200, body: { agents: [] } })
    answer(`GET ${remote(id)}/quotas`, { status: 200, body: { seq: 0, quotas: [] } })
  }
  await openPlugins({ plugins: [plugin('here')] })
}
export const picker = () => dialog().find<HTMLElement>('#plugins-machine')
export async function pick(name: string) {
  await picker().trigger('click')
  await settle()
  const option = dialog()
    .findAll('[role=option]')
    .find((o) => o.text().includes(name))
  await option!.trigger('mousedown')
  await settle()
}
