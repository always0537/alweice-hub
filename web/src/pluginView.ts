// What the plugins dialog (PRD-53) says of what the core sent: whether a plugin can be installed,
// what each agent has of it, what a job does and why one failed.
import { reactive, ref, watch } from 'vue'
import { ApiError, type MachineId } from './api'
import { machineOf, machineReady, machinesState } from './machines'
import type { PluginTurns } from './pluginTurns'
import {
  type Installable,
  type OutsidePlugin,
  type OwnCopy,
  type Plugin,
  type PluginAgent,
  type PluginJob,
  type PluginsFollowed,
  type PluginsSupport,
  type PluginState,
  pluginsSupport,
  updatePlugin,
} from './plugins'
import { session } from './session'
import { texts } from './texts'

/** What the rows of the dialog share. */
export interface PluginsContext {
  machine: MachineId
  /** The machine's name inside a sentence. */
  machineName: string
  followed: PluginsFollowed
  /** The machine's Hub can look for newer plugins, update and move them. */
  hasUpdates: boolean
  updates: PluginUpdates
  turns: PluginTurns
  /** Bringing single agents to what the Hub has. */
  settles: AgentRequests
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

/** The Install button of a plugin, and what is said about it. */
export type InstallChoice =
  | { button: 'ready'; why: null }
  /** `why` is `null` when the reason is each agent's own (`agentNote`). */
  | { button: 'disabled'; why: string | null }
  /** `why` is `null` when it is said elsewhere, or shows by itself. */
  | { button: 'none'; why: string | null }

/** The agent has a copy that is not the Hub's, and not the Hub's to switch. */
export const isOutside = (state: PluginState) => state === 'outside_on' || state === 'outside_off'

/** Whether an agent has it already: the Hub's, or a copy of the user's own. */
export const isThere = (plugin: Plugin) =>
  plugin.installed || plugin.agents.some(({ state }) => isOutside(state))

export const marketplaceNameOf = (plugin: Plugin, { followed }: PluginsContext): string =>
  followed.state.list?.marketplaces.find(({ id }) => id === plugin.marketplace)?.name ??
  texts.unknownMarketplace

/**
 * Words that go on a sentence: `texts.cantInstallPlugin`, `texts.cantInstallNewer`,
 * `texts.cantMovePlugin`.
 */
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
export const canUpdate = (plugin: Plugin) =>
  plugin.update !== undefined && plugin.update !== null && plugin.update.blocked === null

/** What to say of the newer version; `null` when there is none. */
export function updateText({ version, update }: Plugin): string | null {
  if (!update) return null
  if (update.blocked !== null) return texts.cantInstallNewer(whyNot(update.blocked, update.extras))
  return version !== null && update.version !== null && version !== update.version
    ? texts.updateAvailableFromTo(version, update.version)
    : texts.updateAvailable
}

/** For a plugin that is not installed. */
const canInstall = ({ install }: Plugin) => install === 'yes' || install === 'unchecked'

function cantInstall({ name, install, extras }: Plugin): string {
  return install === 'same_name'
    ? texts.pluginSameName(name)
    : texts.cantInstallPlugin(whyNot(install, extras))
}

/** For a plugin that is not installed. */
export function installChoice(plugin: Plugin, agents: PluginAgent[]): InstallChoice {
  if (!canInstall(plugin)) {
    // It is why the user's own copy cannot be moved, too: `cantMove` says so.
    return { button: 'none', why: cantMove(plugin) ? null : cantInstall(plugin) }
  }
  // Moving installs it in the other agents, too. An older Hub, which does not say `others`, moves
  // only the copies: there Install is the way to the other agents.
  if (plugin.move?.others !== undefined && plugin.move.agents.some(canMove)) {
    return { button: 'none', why: null }
  }
  if (agents.length === 0) return { button: 'disabled', why: texts.pluginsNeedAgent }
  const states = agents
    .filter((agent) => agent.available)
    .map((agent) => stateIn(plugin, agent.id))
  if (states.length > 0 && states.every(isOutside)) {
    return { button: 'none', why: null }
  }
  const canTake = states.some((state) => state === 'off' || state === 'leftover')
  return canTake ? { button: 'ready', why: null } : { button: 'disabled', why: null }
}

export const stateIn = (plugin: Plugin, agent: string): PluginState =>
  plugin.agents.find((a) => a.id === agent)?.state ?? 'off'

/** What is still to be done in one agent: its row there says so, and why. */
export function leftIn(plugin: Plugin, agent: string) {
  const { old = null, pending = null } = plugin.agents.find((a) => a.id === agent) ?? {}
  return { old, pending, isBehind: old !== null || pending !== null }
}

export const canMove = (own: OwnCopy) => own.blocked === null

type MoveWords = typeof texts.cantMoveBecause | typeof texts.staysBecause

/** Why a copy from `marketplace`, which is no plugin the Hub offers, cannot be moved. */
function whyFrom(
  marketplace: string | null,
  { followed }: PluginsContext,
  words: MoveWords,
): string {
  if (marketplace === null) return words.fromUnknown
  const isHere = followed.state.list?.marketplaces.some((known) => known.name === marketplace)
  return isHere ? words.from(marketplace) : words.fromElsewhere(marketplace)
}

/** Why the user's own copy in an agent cannot be moved, in `words`; `null` when it can. */
export function whyNotMoved(
  own: OwnCopy,
  context: PluginsContext,
  words: MoveWords,
): string | null {
  switch (own.blocked) {
    case null:
      return null
    case 'other_hub':
      return words.otherHub
    case 'cant_use': {
      const agents = context.followed.state.list?.agents
      return words.cantUse(agents?.find((agent) => agent.id === own.id)?.name ?? own.id)
    }
    default:
      return whyFrom(own.from, context, words)
  }
}

/**
 * Whether an agent has a copy of the user's own and none can be moved. Not of a Hub too old to say
 * anything of moving.
 */
export function cantMove({ move, agents }: Plugin): boolean {
  if (move === undefined || move?.agents.some(canMove)) return false
  return move !== null || agents.some(({ state }) => isOutside(state))
}

/** Why the user's own copies cannot be moved, each reason once; none when one can be. */
export function whyNoneMoved(plugin: Plugin, context: PluginsContext): string[] {
  if (!cantMove(plugin)) return []
  const { name, install, extras, installed, move } = plugin
  if (!installed && !canInstall(plugin)) {
    const why = install === 'same_name' ? texts.pluginSameNameToo(name) : whyNot(install, extras)
    return [texts.cantMovePlugin(why)]
  }
  const words = texts.cantMoveBecause
  const whys = (move?.agents ?? []).map((own) => whyNotMoved(own, context, words))
  const said = whys.length > 0 ? whys : [words.fromUnknown]
  return [...new Set(said)].filter((why) => why !== null).map(texts.cantMovePlugin)
}

/** The same for one no row of the Hub's plugins is about; an older Hub does not say. */
export function whyOutside(found: OutsidePlugin, context: PluginsContext): string | null {
  const words = texts.cantMoveBecause
  if (found.kind === 'other_hub') return texts.cantMovePlugin(words.otherHub)
  if (found.kind !== 'own') return null
  return texts.cantMovePlugin(whyFrom(found.marketplace, context, words))
}

/**
 * What to say of `agent` about the plugin; `null` when there is nothing. `isWhy`: it is why the
 * plugin cannot be installed, so an agent that is not available says so. A copy of the user's own
 * shows as one (AgentSwitches).
 */
export function agentNote(plugin: Plugin, agent: PluginAgent, isWhy = false): string | null {
  switch (stateIn(plugin, agent.id)) {
    case 'cant_use':
      return texts.pluginCantUse(agent.name)
    case 'leftover':
      return `${agent.name} · ${texts.pluginOutside}`
    case 'unavailable':
      return texts.pluginAgentUnavailable(agent.name, agent.reason)
    case 'unknown':
      return texts.pluginAgentUnavailable(agent.name, agent.error)
    default:
      return isWhy && !agent.available
        ? texts.pluginAgentUnavailable(agent.name, agent.reason)
        : null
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
])

/** The agent is not as the list says: it is read again, and why is said all the same. */
const AGENT_CHANGED = new Set(['CANT_USE', 'OUTSIDE', 'UNAVAILABLE'])

/** After the core refused a request: `say` gets what to say of it, when there is something. */
export async function takeRefusal(
  e: unknown,
  followed: PluginsFollowed,
  say: (error: ApiError) => void,
): Promise<void> {
  // Signed out, or the core gone: the whole app shows it.
  if (!session.signedIn || !(e instanceof ApiError)) return
  const isStale = OUT_OF_DATE.has(e.code)
  if (!isStale) say(e)
  if (isStale || AGENT_CHANGED.has(e.code)) await followed.read('all')
}

/** One thing asked of the core at a time, and why the last one was refused. */
export function usePluginRequest(context: () => PluginsContext, plugin = () => '') {
  const busy = ref(false)
  const refused = ref<FailureText | null>(null)

  /** `send` resolves to the job it started; to nothing when it is done already. */
  async function run(send: () => Promise<string | void>) {
    if (busy.value) return
    const { followed, machineName } = context()
    busy.value = true
    refused.value = null
    try {
      const job = await send()
      if (job === undefined) await followed.read('all')
      else await followed.started(job)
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
    let reading: Promise<void>
    try {
      reading = followed.started(await updatePlugin(machine, plugin.name))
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
 * One kind of request about a plugin in a single agent, and why some were refused. For all the
 * rows together, as the updates are.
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
      await followed.started(await send())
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

/** For a button that waits: `aria-disabled`, as a disabled one would lose the focus. */
export const waitingButton = 'aria-disabled:pointer-events-none aria-disabled:opacity-60'
