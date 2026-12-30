import { reactive } from 'vue'
import { viewAgent } from './agentView'
import { ApiError, type MachineId } from './api'
import { inAgent, type PluginsContext, takeRefusal } from './pluginView'
import {
  type HubAgent,
  type Plugin,
  type PluginProject,
  type PluginsFollowed,
  type ProjectSwitch,
  setProjectSwitch,
} from './plugins'
import { texts } from './texts'

export type ProjectSwitches = ReturnType<typeof useProjectSwitches>

type Setting = boolean | null

interface Turn {
  busy: boolean
  wanted: Setting
  made: { on: Setting; until: number } | null
  refused: string | null
}

const problemKey = (project: string, kind: string) => `${project}\n${kind}`
const keyOf = ({ project, kind, plugin }: ProjectSwitch) => [project, kind, plugin].join('\n')

export function useProjectSwitches(m: MachineId, followed: PluginsFollowed) {
  const { state } = followed
  const turns = reactive(new Map<string, Turn>())
  const problems = reactive(new Map<string, { codes: string[]; until: number }>())

  function inList({ project, kind, plugin }: ProjectSwitch): Setting {
    const set = state.list?.projects?.find(({ key }) => key === project)?.set[kind]
    return set !== undefined && Object.hasOwn(set, plugin) ? set[plugin]! : null
  }

  function known(one: ProjectSwitch): Setting {
    const made = turns.get(keyOf(one))?.made
    return made && state.shown < made.until ? made.on : inList(one)
  }

  async function go(one: ProjectSwitch, turn: Turn) {
    for (;;) {
      const on = turn.wanted
      try {
        const { set, problems: codes } = await setProjectSwitch(m, one, on)
        const until = followed.nextReading()
        turn.made = { on: set, until }
        problems.set(problemKey(one.project, one.kind), { codes, until })
      } catch (e) {
        void takeRefusal(e, followed, ({ message }) => {
          if (turn.wanted === on) turn.refused = message
        })
        if (!(e instanceof ApiError)) break
      }
      if (turn.wanted === on || turn.wanted === known(one)) break
    }
    turn.busy = false
  }

  function set(one: ProjectSwitch, on: Setting) {
    const key = keyOf(one)
    if (!turns.has(key)) turns.set(key, { busy: false, wanted: null, made: null, refused: null })
    const turn = turns.get(key)!
    turn.wanted = on
    if (turn.busy) return
    turn.busy = true
    void go(one, turn)
  }

  return {
    set,
    of(one: ProjectSwitch) {
      const turn = turns.get(keyOf(one))
      const busy = turn?.busy ?? false
      return { on: busy ? turn!.wanted : known(one), busy, refused: turn?.refused ?? null }
    },
    forget(one: ProjectSwitch) {
      const turn = turns.get(keyOf(one))
      if (turn) turn.refused = null
    },
    problemsOf(project: PluginProject, kind: string): string[] {
      const said = problems.get(problemKey(project.key, kind))
      return said && state.shown < said.until ? said.codes : (project.problems[kind] ?? [])
    },
  }
}

export interface AgentKind {
  kind: string
  name: string
  agents: HubAgent[]
}

export function kindsOf(agents: HubAgent[]): AgentKind[] {
  const kinds = new Map<string, AgentKind>()
  for (const agent of agents) {
    const { kind, kindName } = agent
    if (!kinds.has(kind)) kinds.set(kind, { kind, name: kindName, agents: [] })
    kinds.get(kind)!.agents.push(agent)
  }
  return [...kinds.values()]
}

export function viewKind(
  plugin: Plugin,
  { kind, name, agents }: AgentKind,
  project: PluginProject,
  context: PluginsContext,
) {
  const id: ProjectSwitch = { project: project.key, kind, plugin: plugin.name }
  const { on: set, busy, refused } = context.projectSwitches.of(id)
  const cantUse = (agent: HubAgent) => inAgent(plugin, agent.id)?.state === 'cant_use'
  const without = agents.map((agent) => ({
    name: agent.name,
    isOn: cantUse(agent) ? null : viewAgent(plugin, agent, context, false).isOn,
  }))
  const canUse = !agents.every(cantUse)
  const first = without[0]!.isOn
  const common = without.every(({ isOn }) => isOn === first) ? first : null
  const isOn = canUse ? (set ?? common) : false
  return {
    id,
    kind,
    name,
    isOn,
    isSet: set !== null,
    busy,
    refused,
    canUse,
    hint: !canUse ? texts.pluginCantUse(name) : isOn === null ? texts.withoutSetting(without) : null,
  }
}
