// The agents and the projects of the machine Services of Settings is about (PRD-72), and what the
// switches of a service show of them. Only the machine's Hub is asked, none of its agents: that would
// run their CLIs, for plugins this page does not show (`followPlugins`).
import { reactive, watch } from 'vue'
import type { MachineId } from './api'
import { onAgentEvent, onMachineResync, onResync } from './events'
import { type HubAgent, listHubPlugins, type PluginProject } from './plugins'
import { kindsOf } from './projectSwitches'
import { isSwitching, type Service, switchOf, type SwitchPlace, whyOf } from './services'
import { texts } from './texts'

/** Follows `machine()`, or nothing while that is `null`, until the scope this is called in ends. */
export function useServiceAgents(machine: () => MachineId | null) {
  const fresh = () => ({
    /** `null` until read. Kept while it is read again, also when that fails. */
    list: null as { agents: HubAgent[]; projects: PluginProject[] } | null,
    /** Why there is no list. */
    error: null as string | null,
    /** The key of the project the page is about, one of `list.projects`; `null`: all of them. */
    project: null as string | null,
  })
  const state = reactive(fresh())
  let read = () => {}

  watch(
    machine,
    (m, _, onCleanup) => {
      Object.assign(state, fresh())
      read = () => {}
      if (m === null) return
      let isGone = false
      let isReading = false
      let isAskedAgain = false

      /** One reading at a time: asked for during one, once more after it. */
      async function readAll(m: MachineId) {
        isAskedAgain = true
        if (isReading) return
        isReading = true
        while (isAskedAgain && !isGone) {
          isAskedAgain = false
          try {
            const { agents, projects = [] } = await listHubPlugins(m)
            if (isGone) return
            Object.assign(state, { list: { agents, projects }, error: null })
            if (!projects.some(({ key }) => key === state.project)) state.project = null
          } catch (e) {
            if (isGone) return
            if (state.list === null) state.error = whyOf(e)
          }
        }
        isReading = false
      }

      read = () => void readAll(m)
      const stops = [
        onAgentEvent((e) => {
          if (e.type === 'plugins.changed' && e.machine === m) read()
        }),
        onResync(() => {
          if (m === 'local') read()
        }),
        onMachineResync((id) => {
          if (id === m) read()
        }),
      ]
      onCleanup(() => {
        isGone = true
        stops.forEach((stop) => stop())
      })
      read()
    },
    { immediate: true },
  )

  return {
    state,
    /** Reads from the beginning, after an error. */
    retry() {
      state.error = null
      read()
    },
  }
}

/** The switch of `service` for each of `agents`, for all projects. */
export function viewAgents(service: Service, machine: MachineId, agents: HubAgent[]) {
  return agents.map(({ id, name }) => {
    const place: SwitchPlace = { machine, agent: id }
    return {
      id,
      name,
      isOn: switchOf(service, place) ?? true,
      busy: isSwitching(service.id, place),
    }
  })
}

/** The switch of `service` in `project` for each kind of `agents`. */
export function viewKinds(
  service: Service,
  machine: MachineId,
  project: string,
  agents: HubAgent[],
) {
  return kindsOf(agents).map(({ kind, name, agents }) => {
    const place: SwitchPlace = { machine, project, kind }
    const set = switchOf(service, place)
    const without = viewAgents(service, machine, agents)
    const first = without[0]!.isOn
    const common = without.every(({ isOn }) => isOn === first) ? first : null
    /** `null`: not the same in all of them. */
    const isOn = set ?? common
    return {
      id: kind,
      name,
      isOn,
      isSet: set !== null,
      mark: set === null ? null : texts.setForProject(name),
      why: isOn === null ? texts.withoutSetting(without) : null,
      busy: isSwitching(service.id, place),
    }
  })
}
