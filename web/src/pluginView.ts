// What the plugins page (PRD-53, PRD-64) says of what the core sent: whether a plugin can be installed
// or moved, what each agent has of it, what a job does and why one failed.
import { reactive, ref, watch } from 'vue'
import { ApiError, type MachineId } from './api'
import { machineOf, machineReady, machinesState } from './machines'
import type { PluginTurns } from './pluginTurns'
import type { ProjectSwitches } from './projectSwitches'
import {
  type FoundPlugin,
  type HubAgent,
  type Installable,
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

/** What the rows of the page share. */
export interface PluginsContext {
  machine: MachineId
  /** The machine's name inside a sentence. */
  machineName: string
  followed: PluginsFollowed
  updates: PluginUpdates
  turns: PluginTurns
  /** Bringing single agents to what the Hub has. */
  settles: AgentRequests
  moves: PluginMoves
  /** What is set for the project the page is about. */
  projectSwitches: ProjectSwitches
  /** Goes to what an agent (its id) has beside the Hub's plugins. */
  showOutside: (agent: string) => void
}

/** The machine's name inside a sentence; empty while it is not known. */
export const machineNameOf = (m: MachineId) =>
  m === 'local' ? texts.thisComputer : (machineOf(m)?.name ?? '')

/** What is said in place of machine `m`'s plugins; `null` when they can be read. */
export function insteadOfPlugins(m: MachineId, support: PluginsSupport): string | null {
  const machine = machineOf(m)
  // The machines are not read yet.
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

/**
 * What is said in place of machine `m`'s agents; `null` when they can be asked for, also of a Hub
 * too old for the plugins.
 */
export function insteadOfAgents(m: MachineId): string | null {
  if (machineReady(m)) return null
  if (machineOf(m) === null) return texts.loading
  return insteadOfPlugins(m, pluginsSupport(m))
}

/** Two of these differ for two plugins of one marketplace: the core takes no account of case. */
export const pluginKey = (marketplace: string | null, name: string | null) =>
  `${marketplace}\n${name?.toLowerCase()}`

export const keyOf = (plugin: Plugin) => pluginKey(plugin.marketplace, plugin.name)

/** The jobs about `plugin`, in the order they were asked for. */
export function jobsOf({ followed }: PluginsContext, plugin: Plugin): PluginJob[] {
  const key = keyOf(plugin)
  return followed.state.jobs.filter((job) => pluginKey(job.marketplace, job.plugin) === key)
}

export const isSameName = (a: string, b: string) => a.toLowerCase() === b.toLowerCase()

export const marketplaceNameOf = (plugin: Plugin, { followed }: PluginsContext): string =>
  followed.state.list?.marketplaces.find(({ id }) => id === plugin.marketplace)?.name ??
  texts.unknownMarketplace

/** The line under the plugin's name. */
export const pluginFacts = (plugin: Plugin, context: PluginsContext): string =>
  [marketplaceNameOf(plugin, context), plugin.version].filter((fact) => fact !== null).join(' · ')

/** What is in it; empty when nobody has looked, or there is nothing. */
export const contentsText = ({ skills, mcpServers }: Plugin): string =>
  [
    skills ? texts.pluginSkills(skills) : null,
    mcpServers ? texts.pluginMcpServers(mcpServers) : null,
  ]
    .filter((part) => part !== null)
    .join(' · ')

/** What to know before using it. */
export const pluginNotes = ({ claudeOnlyText, mcpServers }: Plugin): string[] => [
  ...(claudeOnlyText ? [texts.pluginClaudeOnly] : []),
  ...(mcpServers ? [texts.pluginMcpSignIn] : []),
]

/** Words that go on the sentence `texts.cantInstallNewer`. */
function whyNot(install: Installable, extras: string[]): string {
  switch (install) {
    case 'extras':
      return texts.pluginExtras(extras)
    case 'settings':
      return texts.pluginNeedsSettings
    case 'dependencies':
      return texts.pluginNeedsPlugins
    case 'empty':
      return texts.pluginEmpty
    case 'source':
      return texts.pluginSource
    default:
      return texts.pluginUnreadable
  }
}

/** Whether there is a newer version that can be installed. */
export const canUpdate = (plugin: Plugin) => plugin.update !== null && plugin.update.blocked === null

/** What to say of the newer version; `null` when there is none. */
export function updateText({ version, update }: Plugin): string | null {
  if (!update) return null
  if (update.blocked !== null) return texts.cantInstallNewer(whyNot(update.blocked, update.extras))
  return version !== null && update.version !== null && version !== update.version
    ? texts.updateAvailableFromTo(version, update.version)
    : texts.updateAvailable
}

/** What agent `id` said it has beside the Hub's plugins; `null` when it did not say yet, or cannot. */
const outsideOf = ({ followed }: PluginsContext, id: string) =>
  followed.state.outside.get(id)?.read ?? null

/**
 * Whether agent `id` is known to have a plugin of this name that is not the Hub's. What an earlier
 * install of this Hub left there is none: installing the plugin takes its place. Nor is one that is
 * there only for a project: the agent can have the Hub's for all of them beside it.
 */
export const hasOwnCopy = (context: PluginsContext, id: string, name: string): boolean =>
  outsideOf(context, id)?.plugins.some(
    (found) => found.kind !== 'leftover' && !found.project && isSameName(found.name, name),
  ) ?? false

/**
 * Why a plugin cannot be installed, or one that an agent has not be moved; `null` for a value nobody
 * knows here.
 */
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

/** Why a plugin that is not installed cannot be installed; `null` when it can. */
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

/** Why `found`, which `agent` has, cannot be moved to the Hub; `null` when it can. */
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

/** What there is to say of a switch that takes no press. `isOwnCopy`: `showOutside` tells more. */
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

/** What changes a plugin in more than one agent: one of these at a time. */
export type Change = 'install' | 'update' | 'move' | 'remove'
export const isChange = (kind: PluginJob['kind']): kind is Change =>
  kind === 'install' || kind === 'update' || kind === 'move' || kind === 'remove'

/** What a job that is not finished does now. */
export function jobText(job: PluginJob): string {
  const step = job.step
  return step === null || step === 'changing' ? texts.pluginJob.waiting : texts.pluginJob[step]
}

export interface FailureText {
  text: string
  /** Words from outside, shown under it. */
  detail: string | null
}

/** Why a request or a job failed. */
export function failureText(
  error: { code: string; message: string; detail?: string },
  machineName: string,
  plugin = '',
): FailureText {
  const say = (text: string, detail: string | null = null) => ({ text, detail })
  switch (error.code) {
    case 'DOWNLOAD_FAILED':
      return say(texts.pluginDownloadFailed(machineName), error.message)
    case 'NOT_A_MARKETPLACE':
      return say(texts.notAMarketplace)
    case 'BAD_MARKETPLACE':
      return say(texts.badMarketplace(error.message))
    case 'ALREADY_ADDED':
      return say(texts.marketplaceAlreadyAdded)
    case 'URL_HAS_SECRET':
      return say(texts.marketplaceHasSecret(machineName))
    case 'GIT_NOT_FOUND':
      return say(texts.gitNotInstalled(machineName))
    case 'TIMED_OUT':
      return say(texts.pluginTimedOut)
    case 'BAD_URL':
      return say(texts.marketplaceBadUrl)
    case 'BUSY':
      return say(texts.marketplaceBusy)
    case 'PLUGINS_INSTALLED':
      return say(texts.marketplaceHasPlugins(error.detail ?? ''))
    case 'SAME_NAME':
      return say(texts.pluginSameName(plugin))
    case 'IN_USE':
      return say(texts.pluginInUse)
    default:
      return say(error.message)
  }
}

/** An internal error's message does not say what failed: the row has more buttons than Update. */
export const updateFailureText = (error: { code: string; message: string }, machineName: string) =>
  error.code === 'INTERNAL'
    ? { text: texts.couldntUpdatePlugin(error.message), detail: null }
    : failureText(error, machineName)

/**
 * Codes that say only that the list is out of date: what to say is in it once it is read again.
 */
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

/** The agent is not as the list says: it is read again, and why is said all the same. */
const AGENT_CHANGED = new Set(['CANT_USE', 'OUTSIDE', 'UNAVAILABLE'])

/** Whether the core refused a request for what `switchHint` says once the list is read again. */
export const isOfAgent = (error: ApiError) => AGENT_CHANGED.has(error.code)

/**
 * After the core refused a request: `say` gets what to say of it, when there is something.
 * Resolves to whether what is shown was not right any more, once the list is read again.
 */
export async function takeRefusal(
  e: unknown,
  followed: PluginsFollowed,
  say: (error: ApiError) => void,
): Promise<boolean> {
  // Signed out, or the core gone: the whole app shows it.
  if (!session.signedIn || !(e instanceof ApiError)) return false
  const isStale = OUT_OF_DATE.has(e.code)
  if (!isStale) say(e)
  if (!isStale && !isOfAgent(e)) return false
  await followed.read('all')
  return true
}

/** One thing asked of the core at a time, and why the last one was refused. */
export function usePluginRequest(context: () => PluginsContext, plugin = () => '') {
  const busy = ref(false)
  const refused = ref<FailureText | null>(null)

  /** `send` resolves to the job it started, which is a `kind`; to nothing when it is done already. */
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

export type PluginUpdates = ReturnType<typeof usePluginUpdates>

/**
 * The updates asked of the core, and why some were refused, by `keyOf`. For all the rows
 * together: a search can take a row away while its plugin is still to be asked for.
 */
export function usePluginUpdates(context: () => PluginsContext) {
  /** Those the core has not answered, and those whose job is not read yet. */
  const asking = reactive(new Set<string>())
  const refused = reactive(new Map<string, FailureText>())

  /** Resolves once the core has answered. */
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

  /** Asks for them one after the other, whatever becomes of the ones before. */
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

/** For what is kept about a plugin in one agent. */
export const agentKey = (plugin: Plugin, agent: string) => `${keyOf(plugin)}\n${agent}`

/**
 * Tells of each new job, also one of another page, with whether it is about what has an
 * `agentKey`: what was refused before is of no interest then.
 */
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

/**
 * Settling a plugin in a single agent, and why the core refused some. For all the rows together, as
 * the updates are.
 */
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

/**
 * Moving what single agents have to the Hub, for all the rows together: those of the other agents
 * are not there. A job of the core does not say which agent it is for, so that is kept here. `project` is
 * the key of the one whose own plugin it is; `null`: the agent has it for all.
 */
export function usePluginMoves(context: () => PluginsContext, followed: PluginsFollowed) {
  const { state } = followed
  const asking = reactive(new Set<string>())
  const refused = reactive(new Map<string, FailureText>())
  /** The agent of each job asked for here, by the job's id. */
  const agents = reactive(new Map<string, string>())
  /** Without a project it is an `agentKey`, which `onNewJobs` compares. */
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
      // The list is the Hub's: only the agent can say what became of its own.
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
    /** The agent the job `id` is for; `undefined` when it was asked for elsewhere. */
    agentOf: (id: string) => agents.get(id),
  }
}

/** For a button that waits: `aria-disabled`, as a disabled one would lose the focus. */
export const waitingButton = 'aria-disabled:pointer-events-none aria-disabled:opacity-60'
