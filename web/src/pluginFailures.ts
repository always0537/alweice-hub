// Why a plugin or a marketplace failed, in the words of the plugins page (PRD-53) and of the
// notices about plugins (PRD-67). The service worker runs this too: only `./texts` may be imported
// for more than its types, as anything else would bring Vue into the worker.
import type { Installable } from './plugins'
import { texts } from './texts'

/** Words that go on the sentence `texts.cantInstallNewer`. */
export function whyNot(install: Installable, extras: string[]): string {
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

/** Why something failed, as a push says it. */
export interface NoticeWhy {
  code: string
  message: string
  /** Of `CANT_INSTALL`, as `extras`. */
  blocked?: Installable
  extras?: string[]
  /** Of `AGENTS_FAILED`. `agent` is its name, not its id. */
  failures?: { agent: string; message: string }[]
}

/** The body of a notice: why a plugin could not be updated, or a marketplace not be checked. */
export function noticeReason(
  kind: 'update' | 'check',
  why: NoticeWhy,
  machineName: string,
): string {
  // The title says already that it could not be checked.
  if (kind === 'check') return why.message
  if (why.code === 'CANT_INSTALL' && why.blocked !== undefined) {
    return texts.cantInstallNewer(whyNot(why.blocked, why.extras ?? []))
  }
  if (why.code === 'AGENTS_FAILED' && why.failures !== undefined) {
    return why.failures.map(({ agent, message }) => texts.ofAgent(agent, message)).join('\n')
  }
  const { text, detail } = updateFailureText(why, machineName)
  return detail === null ? text : `${text}\n${detail}`
}
