// Turning plugins on and off in single agents, for all the rows of the plugins page together.
import { reactive } from 'vue'
import { type PluginsContext, useAgentRequests } from './pluginView'
import { type Plugin, type PluginsFollowed, switchPlugin } from './plugins'

export type PluginTurns = ReturnType<typeof usePluginTurns>

export function usePluginTurns(context: () => PluginsContext, followed: PluginsFollowed) {
  const requests = useAgentRequests(context, followed)
  /** What was asked for last, for Try again. */
  const asked = reactive(new Map<string, boolean>())

  function of(plugin: Plugin, agent: string) {
    const text = requests.refusedOf(plugin, agent)
    const on = asked.get(requests.keyIn(plugin, agent)) ?? true
    return {
      busy: requests.isAsking(plugin, agent),
      refused: text === null ? null : { text, on },
    }
  }

  function turn(plugin: Plugin, agent: string, on: boolean) {
    if (requests.isAsking(plugin, agent)) return
    asked.set(requests.keyIn(plugin, agent), on)
    void requests.ask(plugin, agent, () =>
      switchPlugin(context().machine, plugin.name, agent, on),
    )
  }
  return { of, turn, forget: requests.forget }
}
