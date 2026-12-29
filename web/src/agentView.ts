// What the plugins page shows of a plugin in one agent (PRD-55, PRD-63, PRD-64): the state of its
// switch, and what there is to say under the row. Why a switch takes no press is said beside the
// plugin's name.
import { failureText } from './pluginFailures'
import {
  inAgent,
  isUnfinished,
  jobsOf,
  jobText,
  type PluginsContext,
  switchHint,
} from './pluginView'
import { type HubAgent, isTurn, type Plugin, type PluginJob } from './plugins'
import { texts } from './texts'

export type AgentView = ReturnType<typeof viewAgent>

/** `blocked`: the whole plugin is being changed. */
export function viewAgent(
  plugin: Plugin,
  agent: HubAgent,
  context: PluginsContext,
  blocked: boolean,
) {
  const { id, name } = agent
  const { state, pending } = inAgent(plugin, id) ?? { state: 'unknown', pending: null }
  const canSwitch = state === 'on' || state === 'off'
  /** Not by its switch, but where installing it there failed. */
  const canTurnOn = canSwitch || state === 'unknown'
  const isBehind = pending !== null
  const jobs = jobsOf(context, plugin)
  const own = jobs.filter((job) => job.agent === id)
  const turn = context.turns.of(plugin, id)
  const lastTurn = own.filter(isTurn).at(-1)

  const lastSettle = own.filter((job) => job.kind === 'settle').at(-1)
  const isAsked = context.settles.isAsking(plugin, id)
  /** What Try again says while the agent is settled; `null` when it is not. */
  const settling =
    lastSettle && isUnfinished(lastSettle)
      ? jobText(lastSettle)
      : isAsked
        ? texts.pluginJob.waiting
        : null

  /** Why a job failed in this agent; `null` when it did not. */
  function whyIn({ agent: of, error, failures }: PluginJob): string | null {
    if (!error) return null
    const said = failures.find((failure) => failure.agent === id)?.message
    return said ?? (of === id ? failureText(error, context.machineName).text : null)
  }

  /** Switched by another page, or by this one before it was opened again. */
  const isTurnedElsewhere =
    !turn.busy && lastTurn !== undefined && isUnfinished(lastTurn) && !turn.isOver(lastTurn)
  const busy = turn.busy || isTurnedElsewhere
  const canChange = !blocked && settling === null

  function failureOf(): { why: string; on: boolean } | null {
    // Later than a job that failed. Where it cannot be switched any more the switch says why.
    const { refused } = turn
    if (refused && (canSwitch || (canTurnOn && !refused.ofAgent))) {
      return { why: refused.text, on: refused.on }
    }
    // A switch does first what is left to be done: why that failed is said there.
    const isTold = lastTurn !== undefined && !isBehind && turn.isTold(lastTurn)
    const why = isTold ? whyIn(lastTurn) : null
    return why === null ? null : { why, on: lastTurn!.kind === 'turn_on' }
  }
  const failed = failureOf()

  function whyBehind(): string | null {
    if (settling !== null) return null
    const refused = context.settles.refusedOf(plugin, id)
    // Of no interest once the agent is as it should be.
    if (refused !== null && (isBehind || !canSwitch)) return refused
    if (pending?.error) return pending.error
    const last = jobs
      .filter((job) =>
        job.agent === null
          ? isBehind && (job.kind === 'update' || job.kind === 'move')
          : job.agent === id && (job.kind === 'settle' || isBehind),
      )
      .at(-1)
    return last ? whyIn(last) : null
  }
  const why = whyBehind()
  /** One that is set to be off can be there all the same, as an older one. */
  const isMissing = !!pending?.error && state === 'unknown'
  const whyLeft =
    why === null ? null : isMissing ? texts.couldntInstallIn(name, why) : texts.ofAgent(name, why)

  const failure = failed && { ...failed, canRetry: canTurnOn && !blocked && !isBehind }
  const settleText = settling ?? (isBehind ? texts.tryAgain : null)
  /** As the Hub has it; `null`: not known. */
  const isSet = canSwitch || state === 'cant_use' ? state === 'on' : null
  return {
    id,
    name,
    /** `null`: not known. */
    isOn: (canTurnOn ? turn.on : null) ?? isSet,
    busy,
    canPress: canSwitch && canChange && !isTurnedElsewhere,
    canSettle: canChange && !busy,
    hint: switchHint(plugin, agent, context),
    failure,
    whyLeft,
    settleText,
    hasNotes: failure !== null || whyLeft !== null || settleText !== null,
  }
}
