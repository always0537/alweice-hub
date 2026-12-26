<script setup lang="ts">
// A plugin in the agents, in one line: a switch for each when it is installed, and the copies that
// are the user's own, which are not the Hub's to switch. Under the line only what there is to say
// of an agent, by its name: why it cannot be switched, what failed, and what is left to be done.
import { computed, useTemplateRef } from 'vue'
import { type AgentView, isOwnState, viewAgent } from '../../agentView'
import { useKeptFocus } from '../../keptFocus'
import { type PluginsContext, stateIn, waitingButton } from '../../pluginView'
import { type Plugin, settlePlugin } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import ToggleChip from '../ui/ToggleChip.vue'
import PluginFailure from './PluginFailure.vue'

const { plugin, context, blocked } = defineProps<{
  plugin: Plugin
  context: PluginsContext
  /** The whole plugin is being changed. */
  blocked: boolean
}>()

const rootEl = useTemplateRef<HTMLElement>('root')
useKeptFocus(rootEl)

const agents = computed(() =>
  (context.followed.state.list?.agents ?? [])
    .filter((agent) => plugin.installed || isOwnState(stateIn(plugin, agent.id)))
    .map((agent) => viewAgent(plugin, agent, context, blocked)),
)
const withNotes = computed(() => agents.value.filter((one) => plugin.installed && one.hasNotes))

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
  <div
    v-if="agents.length > 0"
    ref="root"
    tabindex="-1"
    role="group"
    :aria-label="texts.pluginAgents(plugin.name)"
    class="flex flex-col gap-2 outline-none"
    data-test="plugin-agents"
  >
    <ul class="flex flex-wrap gap-1.5">
      <li
        v-for="one in agents"
        :key="one.id"
        class="flex max-w-full min-w-0"
        data-test="plugin-agent"
        :data-id="one.id"
      >
        <span
          v-if="one.isOwn"
          class="inline-flex min-h-8 max-w-full items-center rounded-lg border border-dashed border-line-strong px-2.5 py-1 text-[13px] text-fg-2"
          data-test="plugin-own-copy"
        >
          <span class="min-w-0 break-words">{{ texts.yourCopy(one.name, one.isOn) }}</span>
        </span>
        <ToggleChip
          v-else
          :on="one.isOn"
          :label="one.name"
          :busy="one.busy"
          :off-limits="!one.canPress"
          @change="turn(one, $event)"
        />
      </li>
    </ul>
    <ul v-if="withNotes.length > 0" class="flex flex-col gap-2">
      <li
        v-for="one in withNotes"
        :key="one.id"
        class="flex flex-col gap-1"
        :aria-label="one.name"
        data-test="plugin-agent-notes"
        :data-id="one.id"
      >
        <p v-if="one.note" class="text-xs break-words text-fg-2" data-test="plugin-agent-note">
          {{ one.note }}
        </p>
        <PluginFailure
          v-if="one.failure"
          :text="texts.pluginChangeFailed(one.name, one.failure.why)"
          :busy="one.busy"
          :retry="one.failure.canRetry ? () => turn(one, one.failure!.on) : undefined"
        />
        <p
          v-for="text in one.left"
          :key="text"
          class="text-xs break-words text-fg-2"
          data-test="plugin-left"
        >
          {{ texts.ofAgent(one.name, text) }}
        </p>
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
            v-if="!one.note && !one.failure && one.left.length === 0 && !one.whyLeft"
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
  </div>
</template>
