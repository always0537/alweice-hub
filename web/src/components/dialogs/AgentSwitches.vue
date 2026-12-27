<script setup lang="ts">
// The agents of an installed plugin: a switch for each, all of one width and in the same place in
// every row, three to a line. In a narrow page they share the width of the row, as many to a line as
// fit. The widths leave room for a name of eight letters.
import { computed } from 'vue'
import type { AgentView } from '../../agentView'
import type { PluginsContext } from '../../pluginView'
import type { Plugin } from '../../plugins'
import { texts } from '../../texts'
import ToggleChip from '../ui/ToggleChip.vue'

const { plugin, agents, context } = defineProps<{
  plugin: Plugin
  agents: AgentView[]
  context: PluginsContext
}>()

const PER_LINE = 3
const columns = computed(() => Math.min(agents.length, PER_LINE))

function turn({ id }: AgentView, on: boolean) {
  context.settles.forget(plugin, id)
  context.turns.turn(plugin, id, on)
}
</script>

<template>
  <ul
    :aria-label="texts.pluginAgents(plugin.name)"
    class="grid grid-cols-[repeat(auto-fit,minmax(min(100%,112px),1fr))] gap-1.5 @min-[640px]:grid-cols-[repeat(var(--columns),110px)]"
    :style="{ '--columns': columns }"
    data-test="plugin-agents"
  >
    <li
      v-for="one in agents"
      :key="one.id"
      class="flex min-w-0"
      data-test="plugin-agent"
      :data-id="one.id"
    >
      <ToggleChip
        class="w-full @min-[640px]:px-[7px] @max-[340px]:gap-1 @max-[340px]:px-1 @max-[340px]:text-xs"
        :on="one.isOn"
        :label="one.name"
        :why="one.hint?.text"
        :busy="one.busy"
        :off-limits="!one.canPress"
        @change="turn(one, $event)"
      />
    </li>
  </ul>
</template>
