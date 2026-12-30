import { computed, reactive, ref, watch } from 'vue'
import { ApiError, type MachineId } from './api'
import { machineOf, machineReady, machinesState } from './machines'
import { type FailureText, failureText, updateFailureText, whyNot } from './pluginFailures'
import type { PluginTurns } from './pluginTurns'
import type { ProjectSwitches } from './projectSwitches'
import {
  type FoundPlugin,
  type HubAgent,
  movePlugin,
  type OutsideMove,
  type Plugin,
  type PluginJob,
  type PluginsFollowed,
  type PluginsSupport,
  pluginsSupport,
  updatePlugin,
} from './plugins'
import { session } from './session'
import { texts } from './texts'

export interface PluginsContext {
  machine: MachineId
  machineName: string
  followed: PluginsFollowed
  updates: PluginUpdates
  turns: PluginTurns
  settles: AgentRequests
  moves: PluginMoves
  projectSwitches: ProjectSwitches
  showOutside: (agent: string) => void
}

export const machineNameOf = (m: MachineId) =>
  m === 'local' ? texts.thisComputer : (machineOf(m)?.name ?? '')

export function insteadOfPlugins(m: MachineId, support: PluginsSupport): string | null {
  const machine = machineOf(m)
  if (m !== 'local' && machine === null) return texts.loadingPlugins
  const version = machine?.remoteVersion ?? texts.versionUnknown
  switch (support) {
    case 'offline':
      return texts.pluginsOffline(machineNameOf(m))
    case 'incompatible':
      return texts.machineIncompatible(machinesState.localVersion ?? texts.versionUnknown, version)
    case 'outdated':
      return texts.pluginsOutdated(machineNameOf(m), version)
    default:
      return null
  }
}

export function insteadOfAgents(m: MachineId): string | null {
  if (machineReady(m)) return null
  if (machineOf(m) === null) return texts.loading
  return insteadOfPlugins(m, pluginsSupport(m))
}

export const pluginKey = (marketplace: string | null, name: string | null) =>
  `${marketplace}\n${name?.toLowerCase()}`

export const keyOf = (plugin: Plugin) => pluginKey(plugin.marketplace, plugin.name)

export function jobsOf({ followed }: PluginsContext, plugin: Plugin): PluginJob[] {
  const key = keyOf(plugin)
  return followed.state.jobs.filter((job) => pluginKey(job.marketplace, job.plugin) === key)
}

export const isSameName = (a: string, b: string) => a.toLowerCase() === b.toLowerCase()

export const marketplaceNameOf = (plugin: Plugin, { followed }: PluginsContext): string =>
  followed.state.list?.marketplaces.find(({ id }) => id === plugin.marketplace)?.name ??
  texts.unknownMarketplace

export const pluginFacts = (plugin: Plugin, context: PluginsContext): string =>
  [marketplaceNameOf(plugin, context), plugin.version].filter((fact) => fact !== null).join(' · ')

export const contentsText = ({ skills, mcpServers }: Plugin): string =>
  [
    skills ? texts.pluginSkills(skills) : null,
    mcpServers ? texts.pluginMcpServers(mcpServers) : null,
  ]
    .filter((part) => part !== null)
    .join(' · ')

export const pluginNotes = ({ claudeOnlyText, mcpServers }: Plugin): string[] => [
  ...(claudeOnlyText ? [texts.pluginClaudeOnly] : []),
  ...(mcpServers ? [texts.pluginMcpSignIn] : []),
]

export const canUpdate = (plugin: Plugin) => plugin.update !== null && plugin.update.blocked === null

export function updateText({ version, update }: Plugin): string | null {
  if (!update) return null
  if (update.blocked !== null) return texts.cantInstallNewer(whyNot(update.blocked, update.extras))
  return version !== null && update.version !== null && version !== update.version
    ? texts.updateAvailableFromTo(version, update.version)
    : texts.updateAvailable
}

const outsideOf = ({ followed }: PluginsContext, id: string) =>
  followed.state.outside.get(id)?.read ?? null

export const hasOwnCopy = (context: PluginsContext, id: string, name: string): boolean =>
  outsideOf(context, id)?.plugins.some(
    (found) => found.kind !== 'leftover' && !found.project && isSameName(found.name, name),
  ) ?? false

function whyCantHave(why: string, name: string, extras: string[]): string | null {
  const words = texts.cantHave
  switch (why) {
    case 'extras':
      return words.extras(extras)
    case 'settings':
      return words.settings
    case 'dependencies':
      return words.dependencies
    case 'empty':
      return words.empty
    case 'source':
      return words.source
    case 'unreadable':
      return words.unreadable
    case 'same_name':
      return words.sameName(name)
    default:
      return null
  }
}

export function whyNotInstalled(plugin: Plugin, context: PluginsContext): string | null {
  const { install, name, extras } = plugin
  if (install !== 'yes' && install !== 'unchecked') {
    return whyCantHave(install, name, extras) ?? texts.cantHave.unreadable
  }
  const agents = context.followed.state.list?.agents ?? []
  if (agents.length === 0) return texts.pluginsNeedAgent
  const available = agents.filter((agent) => agent.available)
  const hasOwn = (agent: HubAgent) => hasOwnCopy(context, agent.id, name)
  if (available.length > 0 && available.every(hasOwn)) return texts.everyAgentHasOwnCopy
  const canTake = available.some(
    (agent) => !hasOwn(agent) && inAgent(plugin, agent.id)?.state !== 'cant_use',
  )
  return canTake ? null : texts.noAgentCanUse
}

export function whyNotMoved(found: FoundPlugin, agent: string): string | null {
  const { move, blocked, name, marketplace, extras } = found
  if (move !== null) return null
  const words = texts.cantHave
  switch (blocked) {
    case 'no_marketplace':
      return marketplace === null ? words.unknownSource(agent) : words.noMarketplace(marketplace)
    case 'not_offered':
      return words.notOffered(marketplace ?? texts.unknownMarketplace)
    case 'unknown_source':
      return words.unknownSource(agent)
    case 'other_hub':
      return words.otherHub
    case 'leftover':
      return words.leftover(agent)
    case 'cant_use':
      return texts.pluginCantUse(agent)
    case 'tracked':
      return words.tracked
    case 'agent_folder':
      return words.agentFolder
    case 'own_copy':
      return words.ownCopy(agent)
    case 'link':
      return words.link
    case 'project_unreadable':
      return words.projectUnreadable
    case 'busy':
      return words.busy
    case 'missing':
      return words.missing
    case 'account_folder':
      return words.accountFolder(agent)
    case 'failed':
      return words.failed
    default:
      return whyCantHave(blocked ?? '', name, extras) ?? words.other
  }
}

export const inAgent = (plugin: Plugin, agent: string) => plugin.agents.find((a) => a.id === agent)

export const agentNameOf = (id: string, { followed }: PluginsContext): string =>
  followed.state.list?.agents.find((agent) => agent.id === id)?.name ?? id

export interface SwitchHint {
  text: string
  isOwnCopy: boolean
}

export function switchHint(
  plugin: Plugin,
  agent: HubAgent,
  context: PluginsContext,
): SwitchHint | null {
  const say = (text: string, isOwnCopy = false) => ({ text, isOwnCopy })
  switch (inAgent(plugin, agent.id)?.state ?? 'unknown') {
    case 'on':
    case 'off':
      return null
    case 'cant_use':
      return say(texts.pluginCantUse(agent.name))
    case 'unavailable':
      return say(texts.pluginAgentUnavailable(agent.name, agent.reason))
    default: {
      if (hasOwnCopy(context, agent.id, plugin.name)) return say(texts.hasOwnCopy(agent.name), true)
      const error = outsideOf(context, agent.id)?.error ?? null
      if (error !== null) return say(texts.pluginAgentUnavailable(agent.name, error))
      return say(texts.pluginNotKnown(agent.name))
    }
  }
}

export const isUnfinished = (job: PluginJob) => job.state !== 'failed'

export type Change = 'install' | 'update' | 'move' | 'remove'
export const isChange = (kind: PluginJob['kind']): kind is Change =>
  kind === 'install' || kind === 'update' || kind === 'move' || kind === 'remove'

export function jobText(job: PluginJob): string {
  const step = job.step
  return step === null || step === 'changing' ? texts.pluginJob.waiting : texts.pluginJob[step]
}

const OUT_OF_DATE = new Set([
  'NOT_FOUND',
  'ALREADY_INSTALLED',
  'CANT_INSTALL',
  'SAME_NAME',
  'NO_AGENTS',
  'NO_UPDATE',
  'NOTHING_TO_MOVE',
  'PLUGIN_REMOVING',
])

const AGENT_CHANGED = new Set(['CANT_USE', 'OUTSIDE', 'UNAVAILABLE'])

export const isOfAgent = (error: ApiError) => AGENT_CHANGED.has(error.code)

export async function takeRefusal(
  e: unknown,
  followed: PluginsFollowed,
  say: (error: ApiError) => void,
): Promise<boolean> {
  if (!session.signedIn || !(e instanceof ApiError)) return false
  const isStale = OUT_OF_DATE.has(e.code)
  if (!isStale) say(e)
  if (!isStale && !isOfAgent(e)) return false
  await followed.read('all')
  return true
}

export function usePluginRequest(context: () => PluginsContext, plugin = () => '') {
  const busy = ref(false)
  const refused = ref<FailureText | null>(null)

  async function run(kind: PluginJob['kind'] | null, send: () => Promise<string | void>) {
    if (busy.value) return
    const { followed, machineName } = context()
    busy.value = true
    refused.value = null
    try {
      const job = await send()
      if (job === undefined || kind === null) await followed.read('all')
      else await followed.started(job, kind)
    } catch (e) {
      await takeRefusal(e, followed, (error) => {
        refused.value = failureText(error, machineName, plugin())
      })
    } finally {
      busy.value = false
    }
  }
  return { busy, refused, run }
}

export const isAutoUpdateOutdated = (m: MachineId) =>
  pluginsSupport(m, 'plugin-auto-update') === 'outdated'

export function useAutoUpdate(
  context: () => PluginsContext,
  said: () => boolean | null | undefined,
  send: (on: boolean) => Promise<void>,
) {
  const { busy, refused, run } = usePluginRequest(context)
  const pressed = ref<boolean | null>(null)
  const on = computed(() => {
    const now = isAutoUpdateOutdated(context().machine) ? null : (said() ?? null)
    return now === null ? null : (pressed.value ?? now)
  })

  async function turn(to: boolean) {
    if (busy.value) return
    pressed.value = to
    await run(null, () => send(to))
    pressed.value = null
  }
  watch(said, () => (refused.value = null))
  return { on, busy, refused, turn }
}

export type PluginUpdates = ReturnType<typeof usePluginUpdates>

export function usePluginUpdates(context: () => PluginsContext) {
  const asking = reactive(new Set<string>())
  const refused = reactive(new Map<string, FailureText>())

  async function send(plugin: Plugin) {
    const { machine, machineName, followed } = context()
    const key = keyOf(plugin)
    let reading: Promise<unknown>
    try {
      reading = followed.started(await updatePlugin(machine, plugin.name), 'update')
    } catch (e) {
      reading = takeRefusal(e, followed, (error) => {
        refused.set(key, updateFailureText(error, machineName))
      })
    }
    void reading.finally(() => asking.delete(key))
  }

  async function ask(plugins: Plugin[]) {
    const wanted = plugins.filter((plugin) => !asking.has(keyOf(plugin)))
    for (const key of wanted.map(keyOf)) {
      asking.add(key)
      refused.delete(key)
    }
    for (const plugin of wanted) await send(plugin)
  }
  return { asking, refused, ask }
}

export const agentKey = (plugin: Plugin, agent: string) => `${keyOf(plugin)}\n${agent}`

export function onNewJobs(
  followed: PluginsFollowed,
  tell: (isAbout: (key: string) => boolean) => void,
) {
  watch(
    () => followed.state.jobs,
    (jobs, before) => {
      for (const job of jobs.filter(({ id }) => !before.some((old) => old.id === id))) {
        const about = `${pluginKey(job.marketplace, job.plugin)}\n`
        tell((key) => (job.agent === null ? key.startsWith(about) : key === about + job.agent))
      }
    },
  )
}

export type AgentRequests = ReturnType<typeof useAgentRequests>

export function useAgentRequests(context: () => PluginsContext, followed: PluginsFollowed) {
  const asking = reactive(new Set<string>())
  const refused = reactive(new Map<string, string>())
  onNewJobs(followed, (isAbout) => {
    for (const key of [...refused.keys()].filter(isAbout)) refused.delete(key)
  })

  async function ask(plugin: Plugin, agent: string, send: () => Promise<string>) {
    const key = agentKey(plugin, agent)
    if (asking.has(key)) return
    asking.add(key)
    refused.delete(key)
    try {
      await followed.started(await send(), 'settle')
    } catch (e) {
      await takeRefusal(e, followed, (error) => {
        refused.set(key, failureText(error, context().machineName).text)
      })
    } finally {
      asking.delete(key)
    }
  }
  return {
    ask,
    isAsking: (plugin: Plugin, agent: string) => asking.has(agentKey(plugin, agent)),
    refusedOf: (plugin: Plugin, agent: string) => refused.get(agentKey(plugin, agent)) ?? null,
    forget: (plugin: Plugin, agent: string) => void refused.delete(agentKey(plugin, agent)),
  }
}

export type PluginMoves = ReturnType<typeof usePluginMoves>

export function usePluginMoves(context: () => PluginsContext, followed: PluginsFollowed) {
  const { state } = followed
  const asking = reactive(new Set<string>())
  const refused = reactive(new Map<string, FailureText>())
  const agents = reactive(new Map<string, string>())
  const keyIn = (move: OutsideMove, agent: string, project: string | null) => {
    const key = `${pluginKey(move.marketplace, move.plugin)}\n${agent}`
    return project === null ? key : `${key}\n${project}`
  }
  onNewJobs(followed, (isAbout) => {
    for (const key of [...refused.keys()].filter(isAbout)) refused.delete(key)
  })

  async function ask(move: OutsideMove, agent: string, project: string | null) {
    const key = keyIn(move, agent, project)
    if (asking.has(key)) return
    asking.add(key)
    refused.delete(key)
    try {
      const { machine } = context()
      const job = await movePlugin(machine, move.marketplace, move.plugin, [agent], project)
      agents.set(job, agent)
      await followed.started(job, 'move')
      const isOver = !state.jobs.some(({ id }) => id === job)
      if (isOver) await followed.outsideRead(agent)
    } catch (e) {
      const wasStale = await takeRefusal(e, followed, (error) => {
        refused.set(key, failureText(error, context().machineName, move.plugin))
      })
      if (wasStale && state.outside.has(agent)) await followed.readOutside(agent)
    } finally {
      asking.delete(key)
    }
  }
  return {
    ask,
    isAsking: (move: OutsideMove, agent: string, project: string | null) =>
      asking.has(keyIn(move, agent, project)),
    refusedOf: (move: OutsideMove, agent: string, project: string | null) =>
      refused.get(keyIn(move, agent, project)) ?? null,
    agentOf: (id: string) => agents.get(id),
  }
}

/** For a button that waits: `aria-disabled`, as a disabled one would lose the focus. */
export const waitingButton = 'aria-disabled:pointer-events-none aria-disabled:opacity-60'
