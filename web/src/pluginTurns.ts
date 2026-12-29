// Turning plugins on and off in single agents, for all the rows of the plugins page together
// (PRD-63). A press shows at once, and is taken back when the core or the agent says no. One
// request or job goes on at a time for a plugin in an agent; what is pressed meanwhile is asked for
// once that is over, if it is not so already.
//
// What a job has made of it is shown until a reading of everything that began after the job ended
// is there: one that began before can still say what was.
import { effectScope, reactive, watch } from 'vue'
import { failureText } from './pluginFailures'
import {
  agentKey,
  inAgent,
  isOfAgent,
  keyOf,
  onNewJobs,
  type PluginsContext,
  takeRefusal,
} from './pluginView'
import { type Plugin, type PluginJob, type PluginsFollowed, switchPlugin } from './plugins'

export type PluginTurns = ReturnType<typeof usePluginTurns>

interface Turn {
  /** What was pressed last; `null` when nothing goes on. */
  wanted: boolean | null
  /** What the core was asked for last. */
  asked: boolean | null
  /** What a job that worked made of it, until the reading with the number `until` is shown. */
  made: { on: boolean; until: number } | null
  /** Why the core refused the last one. `ofAgent`: because of what the agent is. */
  refused: { text: string; on: boolean; ofAgent: boolean } | null
  /** A job that failed after something else was pressed: there is nothing to say of it. */
  dropped: string | null
}

const NOTHING: Readonly<Turn> = {
  wanted: null,
  asked: null,
  made: null,
  refused: null,
  dropped: null,
}

/** The page calls `stop` when it closes, which also stops `followed`. */
export function usePluginTurns(context: () => PluginsContext, followed: PluginsFollowed) {
  const { state } = followed
  const turns = reactive(new Map<string, Turn>())
  /** The jobs waited for: whether each was seen yet, and whom to tell that it is over. */
  const waiting = new Map<string, { seen: boolean; tell: (worked: boolean) => void }>()

  function look(id: string) {
    const one = waiting.get(id)
    if (one === undefined) return
    const job = state.jobs.find((job) => job.id === id)
    const goesOn = job !== undefined && job.state !== 'failed' && !state.ended.includes(id)
    if (goesOn) one.seen = true
    else if (job !== undefined || one.seen) one.tell(job?.state !== 'failed')
  }

  // Not the component's: it goes on after the page is closed while something is still to be asked.
  const scope = effectScope(true)
  scope.run(() => {
    onNewJobs(followed, (isAbout) => {
      for (const [key, turn] of turns) if (isAbout(key)) turn.refused = null
    })
    // At once: which reading is the next one counts from here.
    watch(
      () => [state.jobs, state.ended],
      () => [...waiting.keys()].forEach(look),
      { flush: 'sync' },
    )
  })

  /** Something was pressed that the core was not asked for yet. */
  const isBehind = () =>
    [...turns.values()].some(({ wanted, asked }) => wanted !== null && wanted !== asked)

  function stop() {
    const end = () => {
      scope.stop()
      followed.stop()
    }
    if (!isBehind()) return end()
    scope.run(() => watch(isBehind, (is) => !is && end()))
  }

  /** Waits until the job `id` is over; `ended` is called right then when it worked. */
  function over(id: string, ended: () => void): Promise<boolean> {
    return new Promise((resolve) => {
      const one = {
        seen: false,
        tell(worked: boolean) {
          waiting.delete(id)
          if (worked) ended()
          resolve(worked)
        },
      }
      waiting.set(id, one)
      look(id)
      if (!waiting.has(id)) return
      void followed.read('jobs').then(() => {
        // Over before anybody saw it.
        if (waiting.has(id) && !one.seen) one.tell(true)
      })
    })
  }

  /** Asks for `on`, and waits until that is done or has failed. */
  async function ask(plugin: Plugin, agent: string, on: boolean, turn: Turn): Promise<boolean> {
    let job: string
    try {
      job = await switchPlugin(context().machine, plugin.name, agent, on)
    } catch (e) {
      // Of what is not wanted any more there is nothing to say.
      const isWanted = turn.wanted === on
      void takeRefusal(e, followed, (error) => {
        const { text } = failureText(error, context().machineName)
        if (isWanted) turn.refused = { text, on, ofAgent: isOfAgent(error) }
      })
      return false
    }
    const worked = await over(job, () => {
      turn.made = { on, until: followed.nextReading() }
      void followed.read('all')
    })
    if (!worked && turn.wanted !== on) turn.dropped = job
    return worked
  }

  /** Whether the agent has it on, as the core says; `null` when it cannot be switched. */
  function isOnNow(plugin: Plugin, agent: string): boolean | null {
    const now = state.list?.plugins.find((other) => keyOf(other) === keyOf(plugin))
    const there = now?.installed ? inAgent(now, agent)?.state : null
    return there === 'on' ? true : there === 'off' ? false : null
  }

  /** Asks for what is wanted until it is so, or cannot be. */
  async function go(plugin: Plugin, agent: string, turn: Turn) {
    while (turn.wanted !== null) {
      const on = turn.wanted
      turn.asked = on
      const worked = await ask(plugin, agent, on, turn)
      if (turn.wanted === on) break
      if (worked) continue
      // Whether it is as it is wanted by now only the agent can tell.
      await followed.read('all')
      const now = isOnNow(plugin, agent)
      if (now === null || now === turn.wanted) break
    }
    turn.wanted = null
  }

  /** What is known of a switch beside what the core's list says. */
  function of(plugin: Plugin, agent: string) {
    const turn = turns.get(agentKey(plugin, agent)) ?? NOTHING
    const made = turn.made !== null && state.shown < turn.made.until ? turn.made : null
    return {
      /** What to show in place of the list's; `null` when that is right. */
      on: turn.wanted ?? made?.on ?? null,
      busy: turn.wanted !== null,
      refused: turn.refused,
      /** Whether why `job`, the last one that switched it, failed is of interest. */
      isTold: (job: PluginJob) => turn.wanted === null && turn.dropped !== job.id,
      /** Whether `job`, still among the jobs, has worked and shows already. */
      isOver: (job: PluginJob) => made !== null && state.ended.includes(job.id),
    }
  }

  function turn(plugin: Plugin, agent: string, on: boolean) {
    const key = agentKey(plugin, agent)
    if (!turns.has(key)) turns.set(key, { ...NOTHING })
    const turn = turns.get(key)!
    const isGoing = turn.wanted !== null
    turn.wanted = on
    turn.refused = null
    if (!isGoing) void go(plugin, agent, turn)
  }

  function forget(plugin: Plugin, agent: string) {
    const turn = turns.get(agentKey(plugin, agent))
    if (turn) turn.refused = null
  }
  return { of, turn, forget, stop }
}
