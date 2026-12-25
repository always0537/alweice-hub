// What the tests about a project's plugins (PRD-54) share: what the core answers.
import type { ItemsView, MachineView, Session } from '../src/api'
import type { ProjectPlugin, ProjectPluginList } from '../src/projectPlugins'

export const plugin = (name: string, over: Partial<ProjectPlugin> = {}): ProjectPlugin => ({
  name,
  description: null,
  version: '1.0.0',
  skills: 1,
  mcpServers: 0,
  claudeOnlyText: false,
  default: 'on',
  set: null,
  blocked: null,
  ...over,
})

export const listed = (over: Partial<ProjectPluginList> = {}) => ({
  status: 200,
  body: {
    project: { name: 'hub', root: '/w' },
    projectError: null,
    agent: { id: 'A1', name: 'work', available: true, reason: null, error: null },
    plugins: [plugin('jira')],
    restart: false,
    ...over,
  },
})

/** What `PUT /api/plugins/sessions/{id}/{name}` answers. */
export const changedTo = (set: boolean | null, restart: boolean) => ({
  status: 200,
  body: { set, restart },
})

/** What `GET /api/sessions/{id}/items` answers for a live `session`. */
export const viewOf = (session: Session, over: Partial<ItemsView> = {}) => ({
  status: 200,
  body: {
    items: [{ type: 'user', text: 'hi' }],
    unavailable: false,
    session,
    pending: [],
    queued: [],
    turnRunning: false,
    seq: 0,
    model: null,
    mode: null,
    models: [],
    modes: [],
    ...over,
  },
})

/** Another machine whose Hub knows about projects' plugins. */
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
  remoteVersion: '0.15.0',
  remoteApi: 1,
  features: ['files', 'plugins', 'project-plugins'],
  ...over,
})
