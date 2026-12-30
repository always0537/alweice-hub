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

export function viewAgent(
  plugin: Plugin,
  agent: HubAgent,
  context: PluginsContext,
  blocked: boolean,
) {
  const { id, name } = agent
  const { state, pending } = inAgent(plugin, id) ?? { state: 'unknown', pending: null }
  const canSwitch = state === 'on' || state === 'off'
  const canTurnOn = canSwitch || state === 'unknown'
  const isBehind = pending !== null
  const jobs = jobsOf(context, plugin)
  const own = jobs.filter((job) => job.agent === id)
  const turn = context.turns.of(plugin, id)
  const lastTurn = own.filter(isTurn).at(-1)

  const lastSettle = own.filter((job) => job.kind === 'settle').at(-1)
  const isAsked = context.settles.isAsking(plugin, id)
  const settling =
    lastSettle && isUnfinished(lastSettle)
      ? jobText(lastSettle)
      : isAsked
        ? texts.pluginJob.waiting
        : null

  function whyIn({ agent: of, error, failures }: PluginJob): string | null {
    if (!error) return null
    const said = failures.find((failure) => failure.agent === id)?.message
    return said ?? (of === id ? failureText(error, context.machineName).text : null)
  }

  const isTurnedElsewhere =
    !turn.busy && lastTurn !== undefined && isUnfinished(lastTurn) && !turn.isOver(lastTurn)
  const busy = turn.busy || isTurnedElsewhere
  const canChange = !blocked && settling === null

  function failureOf(): { why: string; on: boolean } | null {
    const { refused } = turn
    if (refused && (canSwitch || (canTurnOn && !refused.ofAgent))) {
      return { why: refused.text, on: refused.on }
    }
    const isTold = lastTurn !== undefined && !isBehind && turn.isTold(lastTurn)
    const why = isTold ? whyIn(lastTurn) : null
    return why === null ? null : { why, on: lastTurn!.kind === 'turn_on' }
  }
  const failed = failureOf()

  function whyBehind(): string | null {
    if (settling !== null) return null
    const refused = context.settles.refusedOf(plugin, id)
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
  const isMissing = !!pending?.error && state === 'unknown'
  const whyLeft =
    why === null ? null : isMissing ? texts.couldntInstallIn(name, why) : texts.ofAgent(name, why)

  const failure = failed && { ...failed, canRetry: canTurnOn && !blocked && !isBehind }
  const settleText = settling ?? (isBehind ? texts.tryAgain : null)
  const isSet = canSwitch || state === 'cant_use' ? state === 'on' : null
  return {
    id,
    name,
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
