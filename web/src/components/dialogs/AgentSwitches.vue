<script setup lang="ts">
// The agents of an installed plugin: a switch for each.
import { computed } from 'vue'
import type { AgentView } from '../../agentView'
import type { PluginsContext } from '../../pluginView'
import type { Plugin } from '../../plugins'
import { texts } from '../../texts'
import SwitchGrid from './SwitchGrid.vue'

const { plugin, agents, context } = defineProps<{
  plugin: Plugin
  agents: AgentView[]
  context: PluginsContext
}>()

const switches = computed(() =>
  agents.map(({ id, name, isOn, busy, hint, canPress }) => ({
    id,
    name,
    isOn,
    busy,
    why: hint?.text,
    offLimits: !canPress,
  })),
)

function turn(id: string, on: boolean) {
  context.settles.forget(plugin, id)
  context.turns.turn(plugin, id, on)
}
</script>

<template>
  <SwitchGrid
    of="plugin"
    :label="texts.pluginAgents(plugin.name)"
    :switches="switches"
    @change="turn"
  />
</template>
