// What the plugins page shows of a plugin in one agent (PRD-55, PRD-63): the state of its switch,
// and what there is to say under it.
import {
  agentNote,
  cantMove,
  failureText,
  isOutside,
  isUnfinished,
  jobsOf,
  jobText,
  leftIn,
  type PluginsContext,
  stateIn,
} from './pluginView'
import { isTurn, type Plugin, type PluginAgent, type PluginJob } from './plugins'
import { texts } from './texts'

export type AgentView = ReturnType<typeof viewAgent>

/** `blocked`: the whole plugin is being changed. */
export function viewAgent(
  plugin: Plugin,
  agent: PluginAgent,
  context: PluginsContext,
  blocked: boolean,
) {
  const { id, name } = agent
  const state = stateIn(plugin, id)
  const canSwitch = state === 'on' || state === 'off'
  const { old, pending, isBehind } = leftIn(plugin, id)
  const jobs = jobsOf(context, plugin)
  const own = jobs.filter((job) => job.agent === id)
  const turn = context.turns.of(plugin, id)
  const lastTurn = own.filter(isTurn).at(-1)

  // The Hub installs what is missing by itself, in one job for all plugins.
  const isFilling =
    pending !== null &&
    pending.error === null &&
    context.followed.state.jobs.some(
      (job) => job.kind === 'settle' && job.plugin === null && isUnfinished(job),
    )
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
    // Later than a job that failed. When it cannot be switched any more the note says why.
    if (turn.refused && canSwitch) return { why: turn.refused.text, on: turn.refused.on }
    // A switch does first what is left to be done: why that failed is said there.
    const isTold = lastTurn !== undefined && pending === null && turn.isTold(lastTurn)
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
          : job.agent === id && (job.kind === 'settle' || pending !== null),
      )
      .at(-1)
    return last ? whyIn(last) : null
  }
  const why = whyBehind()
  /** Not even the Hub's copy is there. */
  const isMissing = !!pending?.error && state === 'off' && old === null && !pending.ownLeft
  const whyLeft =
    why === null ? null : isMissing ? texts.couldntInstallIn(name, why) : texts.ofAgent(name, why)

  /** What the agent has that it should not. */
  const left = []
  if (pending?.ownLeft) left.push(texts.ownCopyLeft)
  if (old) left.push(old.version === null ? texts.stillHasEarlier : texts.stillOnVersion(old.version))

  // Only one Try again at a time: a switch that failed has its own.
  const hasSettle =
    settling !== null || pending !== null || (old !== null && failed === null)

  // Said once: it is why the user's own copy there cannot be moved, too.
  const isSaidOfMove =
    cantMove(plugin) &&
    plugin.move?.agents.some((copy) => copy.id === id && copy.blocked === 'cant_use')

  const notes = {
    note: isSaidOfMove ? null : agentNote(plugin, agent),
    failure: failed && { ...failed, canRetry: canSwitch && !blocked && pending === null },
    left,
    whyLeft,
    settleText: hasSettle ? (settling ?? texts.tryAgain) : null,
  }
  const said = isFilling
    ? { note: null, failure: null, left: [], whyLeft: null, settleText: null }
    : notes
  return {
    id,
    name,
    isOwn: isOutside(state),
    isOn: (canSwitch ? turn.on : null) ?? (state === 'on' || state === 'outside_on'),
    busy: busy || isFilling,
    canPress: canSwitch && canChange && !isFilling && !isTurnedElsewhere,
    canSettle: canChange && !busy,
    ...said,
    hasNotes:
      said.note !== null ||
      said.failure !== null ||
      said.left.length > 0 ||
      said.whyLeft !== null ||
      said.settleText !== null,
  }
}
