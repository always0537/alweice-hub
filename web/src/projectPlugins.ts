// The plugins of the project one conversation works in (PRD-54): which of the installed ones its
// agent uses there. What is set for the project goes before what is chosen in the Plugins dialog
// (`default`); a conversation is given it when it starts or is resumed.
import { reactive } from 'vue'
import { ApiError, type MachineId, request, SLOW_TIMEOUT_MS } from './api'
import { onAgentEvent, onMachineResync, onResync } from './events'
import { type PluginAgent, pluginsSupport } from './plugins'
import { session } from './session'
import { texts } from './texts'

/** Why switching a plugin would change nothing. */
export type Blocked =
  | 'unavailable'
  | 'unknown'
  | 'outside'
  | 'cant_use'
  | 'not_installed'
  | 'off_in_agent'
  | 'excluded'
  | 'unreadable'

export interface ProjectPlugin {
  name: string
  description: string | null
  version: string | null
  skills: number
  mcpServers: number
  claudeOnlyText: boolean
  /** How the agent has it where nothing is set; `null` when that is not known. */
  default: 'on' | 'off' | null
  /** What is set for the project; `null`: as the default. */
  set: boolean | null
  blocked: Blocked | null
}

export interface ProjectPluginList {
  /** `null` when nobody can tell which it is: nothing can be set then. */
  project: { name: string; root: string } | null
  projectError: string | null
  agent: PluginAgent
  plugins: ProjectPlugin[]
  /** The conversation runs with other switches than are set now. */
  restart: boolean
}

export const projectPluginsSupport = (m: MachineId) => pluginsSupport(m, 'project-plugins')

const at = (...parts: string[]) =>
  ['/api/plugins/sessions', ...parts.map(encodeURIComponent)].join('/')

/** Slow: the core asks the agent. */
export async function listProjectPlugins(m: MachineId, id: string): Promise<ProjectPluginList> {
  const res = await request('GET', at(id), undefined, SLOW_TIMEOUT_MS, {
    machine: m,
    quiet: true,
    apiErrors: true,
  })
  return (await res.json()) as ProjectPluginList
}

/** `on`: `null` goes back to the default. Can be slow: the core may have folders to prepare. */
export async function setProjectPlugin(
  m: MachineId,
  id: string,
  name: string,
  on: boolean | null,
): Promise<{ set: boolean | null; restart: boolean }> {
  const res = await request('PUT', at(id, name), { on }, SLOW_TIMEOUT_MS, {
    machine: m,
    apiErrors: true,
  })
  return (await res.json()) as { set: boolean | null; restart: boolean }
}

/** One plugin being changed, or why the last change failed. */
export interface PluginChange {
  busy: boolean
  error: string | null
}

export interface ProjectPluginsRead {
  /** `null` until read. Kept while it is read again, also when that fails. */
  list: ProjectPluginList | null
  /** Why there is no list. */
  error: string | null
  /** By the plugin's name. */
  changes: Map<string, PluginChange>
}

export type ProjectPluginsFollowed = ReturnType<typeof followProjectPlugins>

/** Reads the plugins of conversation `id`'s project and keeps them up to date until `stop`. */
export function followProjectPlugins(m: MachineId, id: string) {
  const state = reactive<ProjectPluginsRead>({ list: null, error: null, changes: new Map() })
  let isWanted = false
  let reading: Promise<void> | null = null
  let stopped = false
  // Goes up with what makes a reading under way too old to be taken.
  let version = 0

  /** Resolves once a reading that began after this call is in `state`. */
  function read(): Promise<void> {
    if (stopped) return Promise.resolve()
    isWanted = true
    reading ??= readWanted()
    return reading
  }

  async function readWanted() {
    while (isWanted && !stopped) {
      isWanted = false
      await readOnce()
    }
    reading = null
  }

  async function readOnce() {
    const began = version
    try {
      const list = await listProjectPlugins(m, id)
      if (stopped) return
      if (began !== version) {
        isWanted = true
        return
      }
      state.list = list
      state.error = null
    } catch (e) {
      if (stopped || state.list !== null) return
      state.error = e instanceof ApiError ? e.message : texts.unreachable
    }
  }

  /** Reads from the beginning, after an error. */
  function retry() {
    state.error = null
    return read()
  }

  async function change(name: string, on: boolean | null): Promise<void> {
    if (state.changes.get(name)?.busy) return
    state.changes.set(name, { busy: true, error: null })
    let error: string | null = null
    try {
      const now = await setProjectPlugin(m, id, name, on)
      version++
      const list = state.list
      const plugin = list?.plugins.find((p) => p.name === name)
      if (list && plugin) {
        plugin.set = now.set
        list.restart = now.restart
      }
    } catch (e) {
      // Signed out, or the core gone: the whole app shows it.
      if (session.signedIn && e instanceof ApiError) {
        const isRemoved = e.status === 404
        if (!isRemoved) error = e.message
        if (isRemoved || e.code === 'NO_PROJECT') await read()
      }
    }
    state.changes.set(name, { busy: false, error })
  }

  /** The conversation ended or runs again: whether it needs a restart is not known any more. */
  function runChanged(isRunning: boolean) {
    version++
    if (state.list) state.list.restart = false
    if (isRunning) void read()
  }

  const stops = [
    onAgentEvent((e) => {
      if (e.type === 'plugins.changed' && e.machine === m && e.data?.done === true) void read()
    }),
    onResync(() => {
      if (m === 'local') void read()
    }),
    onMachineResync((machine) => {
      if (machine === m) void read()
    }),
  ]
  function stop() {
    stopped = true
    for (const end of stops) end()
  }

  void read()
  return { state, read, retry, change, runChanged, stop }
}
