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
  wanted: boolean | null
  asked: boolean | null
  made: { on: boolean; until: number } | null
  refused: { text: string; on: boolean; ofAgent: boolean } | null
  dropped: string | null
}

const NOTHING: Readonly<Turn> = {
  wanted: null,
  asked: null,
  made: null,
  refused: null,
  dropped: null,
}

export function usePluginTurns(context: () => PluginsContext, followed: PluginsFollowed) {
  const { state } = followed
  const turns = reactive(new Map<string, Turn>())
  const waiting = new Map<string, { seen: boolean; tell: (worked: boolean) => void }>()

  function look(id: string) {
    const one = waiting.get(id)
    if (one === undefined) return
    const job = state.jobs.find((job) => job.id === id)
    const goesOn = job !== undefined && job.state !== 'failed' && !state.ended.includes(id)
    if (goesOn) one.seen = true
    else if (job !== undefined || one.seen) one.tell(job?.state !== 'failed')
  }

  const scope = effectScope(true)
  scope.run(() => {
    onNewJobs(followed, (isAbout) => {
      for (const [key, turn] of turns) if (isAbout(key)) turn.refused = null
    })
    watch(
      () => [state.jobs, state.ended],
      () => [...waiting.keys()].forEach(look),
      { flush: 'sync' },
    )
  })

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
        if (waiting.has(id) && !one.seen) one.tell(true)
      })
    })
  }

  async function ask(plugin: Plugin, agent: string, on: boolean, turn: Turn): Promise<boolean> {
    let job: string
    try {
      job = await switchPlugin(context().machine, plugin.name, agent, on)
    } catch (e) {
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

  function isOnNow(plugin: Plugin, agent: string): boolean | null {
    const now = state.list?.plugins.find((other) => keyOf(other) === keyOf(plugin))
    const there = now?.installed ? inAgent(now, agent)?.state : null
    return there === 'on' ? true : there === 'off' ? false : null
  }

  async function go(plugin: Plugin, agent: string, turn: Turn) {
    while (turn.wanted !== null) {
      const on = turn.wanted
      turn.asked = on
      const worked = await ask(plugin, agent, on, turn)
      if (turn.wanted === on) break
      if (worked) continue
      await followed.read('all')
      const now = isOnNow(plugin, agent)
      if (now === null || now === turn.wanted) break
    }
    turn.wanted = null
  }

  function of(plugin: Plugin, agent: string) {
    const turn = turns.get(agentKey(plugin, agent)) ?? NOTHING
    const made = turn.made !== null && state.shown < turn.made.until ? turn.made : null
    return {
      on: turn.wanted ?? made?.on ?? null,
      busy: turn.wanted !== null,
      refused: turn.refused,
      isTold: (job: PluginJob) => turn.wanted === null && turn.dropped !== job.id,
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
