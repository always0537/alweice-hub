import { reactive, watch } from 'vue'
import type { MachineId } from './api'
import { onAgentEvent, onMachineResync, onResync } from './events'
import { type HubAgent, listHubPlugins, type PluginProject } from './plugins'
import { kindsOf } from './projectSwitches'
import { type Account, isSwitching, switchOf, type SwitchPlace, whyOf } from './services'
import { texts } from './texts'

export function useServiceAgents(machine: () => MachineId | null) {
  const fresh = () => ({
    list: null as { agents: HubAgent[]; projects: PluginProject[] } | null,
    error: null as string | null,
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
    retry() {
      state.error = null
      read()
    },
  }
}

export function viewAgents(account: Account, machine: MachineId, agents: HubAgent[]) {
  return agents.map(({ id, name }) => {
    const place: SwitchPlace = { machine, agent: id }
    return {
      id,
      name,
      isOn: switchOf(account, place) ?? account.startsOn,
      busy: isSwitching(account.id, place),
    }
  })
}

export function viewKinds(
  account: Account,
  machine: MachineId,
  project: string,
  agents: HubAgent[],
) {
  return kindsOf(agents).map(({ kind, name, agents }) => {
    const place: SwitchPlace = { machine, project, kind }
    const set = switchOf(account, place)
    const without = viewAgents(account, machine, agents)
    const first = without[0]!.isOn
    const common = without.every(({ isOn }) => isOn === first) ? first : null
    const isOn = set ?? common
    return {
      id: kind,
      name,
      isOn,
      isSet: set !== null,
      mark: set === null ? null : texts.setForProject(name),
      why: isOn === null ? texts.withoutSetting(without) : null,
      busy: isSwitching(account.id, place),
    }
  })
}
