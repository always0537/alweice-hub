<script setup lang="ts">
// Under a plugin's row, by the agent's name: what failed there, and what is left to be done.
import type { AgentView } from '../../agentView'
import { type PluginsContext, waitingButton } from '../../pluginView'
import { type Plugin, settlePlugin } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import PluginFailure from './PluginFailure.vue'

const { plugin, agents, context } = defineProps<{
  plugin: Plugin
  /** Those there is something to say of. */
  agents: AgentView[]
  context: PluginsContext
}>()

function turn({ id }: AgentView, on: boolean) {
  context.settles.forget(plugin, id)
  context.turns.turn(plugin, id, on)
}

function settle(one: AgentView) {
  if (!one.canSettle) return
  context.turns.forget(plugin, one.id)
  void context.settles.ask(plugin, one.id, () =>
    settlePlugin(context.machine, plugin.name, one.id),
  )
}
</script>

<template>
  <ul class="flex flex-col gap-2">
    <li
      v-for="one in agents"
      :key="one.id"
      class="flex flex-col gap-1"
      :aria-label="one.name"
      data-test="plugin-agent-notes"
      :data-id="one.id"
    >
      <PluginFailure
        v-if="one.failure"
        :text="texts.pluginChangeFailed(one.name, one.failure.why)"
        :busy="one.busy"
        :retry="one.failure.canRetry ? () => turn(one, one.failure!.on) : undefined"
      />
      <p
        v-if="one.whyLeft"
        class="text-xs break-words whitespace-pre-line text-error"
        role="alert"
        data-test="plugin-left-why"
      >
        {{ one.whyLeft }}
      </p>
      <div v-if="one.settleText" class="flex flex-wrap items-center gap-x-2 gap-y-1">
        <!-- Nothing above says whose it is. -->
        <span
          v-if="!one.failure && !one.whyLeft"
          class="min-w-0 text-xs break-words text-fg-2"
          data-test="plugin-settle-agent"
          >{{ one.name }}</span
        >
        <Btn
          size="sm"
          :class="waitingButton"
          :aria-disabled="!one.canSettle || undefined"
          data-test="plugin-settle"
          @click="settle(one)"
        >
          {{ one.settleText }}
        </Btn>
      </div>
    </li>
  </ul>
</template>
