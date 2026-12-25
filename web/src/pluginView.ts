// What the plugins dialog (PRD-53) says of what the core sent: whether a plugin can be installed,
// what each agent has of it, what a job does and why one failed.
import { ref } from 'vue'
import { ApiError, type MachineId } from './api'
import { machineOf, machinesState } from './machines'
import type {
  Plugin,
  PluginAgent,
  PluginJob,
  PluginsFollowed,
  PluginsSupport,
  PluginState,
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

/** Two of these differ for two plugins of one marketplace: the core takes no account of case. */
export const pluginKey = (marketplace: string | null, name: string | null) =>
  `${marketplace}\n${name?.toLowerCase()}`

export const isSameName = (a: string, b: string) => a.toLowerCase() === b.toLowerCase()

/** The Install button of a plugin, and what is said about it. */
export type InstallChoice =
  | { button: 'ready'; why: null }
  /** `why` is `null` when the reason is each agent's own (`agentNote`). */
  | { button: 'disabled'; why: string | null }
  | { button: 'none'; why: string }

const isOutside = (state: PluginState) => state === 'outside_on' || state === 'outside_off'

function whyNot(plugin: Plugin): string | null {
  switch (plugin.install) {
    case 'yes':
    case 'unchecked':
      return null
    case 'extras':
      return texts.pluginExtras(plugin.extras)
    case 'settings':
      return texts.pluginNeedsSettings
    case 'dependencies':
      return texts.pluginNeedsPlugins
    case 'empty':
      return texts.pluginEmpty
    case 'source':
      return texts.pluginSource
    case 'same_name':
      return texts.pluginSameName(plugin.name)
    default:
      return texts.pluginUnreadable
  }
}

/** For a plugin that is not installed. */
export function installChoice(plugin: Plugin, agents: PluginAgent[]): InstallChoice {
  const why = whyNot(plugin)
  if (why !== null) return { button: 'none', why }
  if (agents.length === 0) return { button: 'disabled', why: texts.pluginsNeedAgent }
  const states = agents
    .filter((agent) => agent.available)
    .map((agent) => stateIn(plugin, agent.id))
  if (states.length > 0 && states.every(isOutside)) {
    return { button: 'none', why: texts.pluginOutsideEverywhere }
  }
  const canTake = states.some((state) => state === 'off' || state === 'leftover')
  return canTake ? { button: 'ready', why: null } : { button: 'disabled', why: null }
}

export const stateIn = (plugin: Plugin, agent: string): PluginState =>
  plugin.agents.find((a) => a.id === agent)?.state ?? 'off'

/**
 * What to say of `agent` about the plugin; `null` when there is nothing. `isWhy`: it is why the
 * plugin cannot be installed, so an agent that is not available says so.
 */
export function agentNote(plugin: Plugin, agent: PluginAgent, isWhy = false): string | null {
  switch (stateIn(plugin, agent.id)) {
    case 'cant_use':
      return texts.pluginCantUse(agent.name)
    case 'outside_on':
      return `${agent.name} · ${texts.pluginOutside} · ${texts.pluginOn}`
    case 'outside_off':
      return `${agent.name} · ${texts.pluginOutside} · ${texts.pluginOff}`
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
    default:
      return say(error.message)
  }
}

/**
 * Codes that say only that the list is out of date: what to say is in it once it is read again.
 */
const OUT_OF_DATE = new Set([
  'NOT_FOUND',
  'ALREADY_INSTALLED',
  'CANT_INSTALL',
  'SAME_NAME',
  'NO_AGENTS',
])

/** The agent is not as the list says: it is read again, and why is said all the same. */
const AGENT_CHANGED = new Set(['CANT_USE', 'OUTSIDE', 'UNAVAILABLE'])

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
      // Signed out, or the core gone: the whole app shows it.
      if (!session.signedIn || !(e instanceof ApiError)) return
      const isStale = OUT_OF_DATE.has(e.code)
      if (!isStale) refused.value = failureText(e, machineName, plugin())
      if (isStale || AGENT_CHANGED.has(e.code)) await followed.read('all')
    } finally {
      busy.value = false
    }
  }
  return { busy, refused, run }
}

/** For a button that waits: `aria-disabled`, as a disabled one would lose the focus. */
export const waitingButton = 'aria-disabled:pointer-events-none aria-disabled:opacity-60'
