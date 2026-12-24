<script setup lang="ts">
// An installed plugin in one agent: its switch, or why there is none. The switch shows what the
// agent said last; a press only shows as going on until the job has ended and the agent was
// asked again.
import { computed, useTemplateRef } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import {
  agentNote,
  failureText,
  isUnfinished,
  pluginKey,
  type PluginsContext,
  stateIn,
  usePluginRequest,
} from '../../pluginView'
import { type Plugin, type PluginAgent, switchPlugin } from '../../plugins'
import { texts } from '../../texts'
import Switch from '../ui/Switch.vue'
import PluginFailure from './PluginFailure.vue'

const { plugin, agent, context, blocked } = defineProps<{
  plugin: Plugin
  agent: PluginAgent
  context: PluginsContext
  /** The whole plugin is being changed. */
  blocked: boolean
}>()

const itemEl = useTemplateRef<HTMLElement>('item')
useKeptFocus(itemEl)

const state = computed(() => stateIn(plugin, agent.id))
const canSwitch = computed(() => state.value === 'on' || state.value === 'off')
/** Someone else's plugin is not the Hub's to switch. */
const hasSwitch = computed(() => state.value !== 'outside_on' && state.value !== 'outside_off')
const note = computed(() => agentNote(plugin, agent))

const job = computed(() => {
  const key = pluginKey(plugin.marketplace, plugin.name)
  return context.followed.state.jobs
    .filter((job) => job.kind === 'turn_on' || job.kind === 'turn_off')
    .filter((job) => job.agent === agent.id && pluginKey(job.marketplace, job.plugin) === key)
    .at(-1)
})

const { busy: asking, refused, run } = usePluginRequest(() => context)
const busy = computed(() => asking.value || (job.value !== undefined && isUnfinished(job.value)))

/** What was asked for last, for Try again. */
let asked = true

function turn(on: boolean) {
  if (busy.value) return
  asked = on
  void run(() => switchPlugin(context.machine, plugin.name, agent.id, on))
}
defineExpose({ agent: computed(() => agent.id), turn })

const failure = computed(() => {
  // Later than a job that failed. When it cannot be switched any more the note says why.
  if (refused.value && canSwitch.value) return { why: refused.value.text, on: asked }
  const failed = job.value
  if (failed?.error) {
    const why = failed.failures[0]?.message ?? failureText(failed.error, context.machineName).text
    return { why, on: failed.kind === 'turn_on' }
  }
  return null
})
</script>

<template>
  <li
    ref="item"
    tabindex="-1"
    class="flex flex-col gap-1 outline-none"
    :aria-label="agent.name"
    data-test="plugin-agent"
    :data-id="agent.id"
  >
    <div v-if="hasSwitch" class="flex items-center gap-2">
      <Switch
        :on="state === 'on'"
        :label="agent.name"
        :disabled="!canSwitch || blocked"
        :busy="busy"
        @change="turn"
      />
      <span class="min-w-0 text-[13px] break-words" aria-hidden="true">{{ agent.name }}</span>
    </div>
    <p v-if="note" class="text-xs break-words text-fg-2" data-test="plugin-agent-note">
      {{ note }}
    </p>
    <PluginFailure
      v-if="failure"
      :text="texts.pluginChangeFailed(agent.name, failure.why)"
      :busy="busy"
      :retry="canSwitch && !blocked ? () => turn(failure!.on) : undefined"
    />
  </li>
</template>
