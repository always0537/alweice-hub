<script setup lang="ts">
// An installed plugin in one agent: its switch, or why there is none. The switch shows what the
// agent said last; a press only shows as going on until the job has ended and the agent was
// asked again. An agent that has not got what the Hub has says so, with Try again, which settles
// it.
import { computed, useTemplateRef, watch } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import {
  agentNote,
  failureText,
  isUnfinished,
  jobsOf,
  jobText,
  leftIn,
  type PluginsContext,
  stateIn,
  usePluginRequest,
  waitingButton,
} from '../../pluginView'
import {
  type Plugin,
  type PluginAgent,
  type PluginJob,
  settlePlugin,
  switchPlugin,
} from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Switch from '../ui/Switch.vue'
import PluginFailure from './PluginFailure.vue'

const {
  plugin,
  agent,
  context,
  blocked,
  whyNotMoved = null,
} = defineProps<{
  plugin: Plugin
  agent: PluginAgent
  context: PluginsContext
  /** The whole plugin is being changed. */
  blocked: boolean
  /** Why the user's own copy there cannot be moved to the Hub, when that is to be said here. */
  whyNotMoved?: string | null
}>()
/** What can be done about the user's own copy, beside what is said of it. */
defineSlots<{ default?: () => unknown }>()

const itemEl = useTemplateRef<HTMLElement>('item')
useKeptFocus(itemEl)

const state = computed(() => stateIn(plugin, agent.id))
const canSwitch = computed(() => state.value === 'on' || state.value === 'off')
/** Someone else's plugin is not the Hub's to switch. */
const hasSwitch = computed(() => state.value !== 'outside_on' && state.value !== 'outside_off')
const note = computed(() => agentNote(plugin, agent))

const jobs = computed(() => jobsOf(context, plugin))
/** The jobs about this agent alone. */
const own = computed(() => jobs.value.filter((job) => job.agent === agent.id))
const isSwitching = (job: PluginJob) => job.kind === 'turn_on' || job.kind === 'turn_off'
const job = computed(() => own.value.filter(isSwitching).at(-1))

const { busy: asking, refused, run } = usePluginRequest(() => context)
const busy = computed(() => asking.value || (job.value !== undefined && isUnfinished(job.value)))

/** What was asked for last, for Try again. */
let asked = true

function turn(on: boolean) {
  if (busy.value) return
  asked = on
  settleRefused.value = null
  void run(() => switchPlugin(context.machine, plugin.name, agent.id, on))
}
defineExpose({ agent: computed(() => agent.id), turn })

const left = computed(() => leftIn(plugin, agent.id))

/** Why a job failed in this agent; `null` when it did not. */
function whyIn({ agent: of, error, failures }: PluginJob): string | null {
  if (!error) return null
  const said = failures.find((failure) => failure.agent === agent.id)?.message
  return said ?? (of === agent.id ? failureText(error, context.machineName).text : null)
}

const failure = computed(() => {
  // Later than a job that failed. When it cannot be switched any more the note says why.
  if (refused.value && canSwitch.value) return { why: refused.value.text, on: asked }
  // A switch does first what is left to be done: why that failed is said there.
  const why = job.value && left.value.pending === null ? whyIn(job.value) : null
  return why === null ? null : { why, on: job.value!.kind === 'turn_on' }
})

const {
  busy: settleAsked,
  refused: settleRefused,
  run: runSettle,
} = usePluginRequest(() => context)
/** What Try again says while the agent is settled; `null` when it is not. */
const settling = computed(() => {
  const last = own.value.filter((job) => job.kind === 'settle').at(-1)
  if (last && isUnfinished(last)) return jobText(last)
  return settleAsked.value ? texts.pluginJob.waiting : null
})

function settle() {
  if (settling.value !== null || blocked || busy.value) return
  refused.value = null
  void runSettle(() => settlePlugin(context.machine, plugin.name, agent.id))
}

// What was refused is said until something later is done, also for another page.
watch(
  () => jobs.value.filter((job) => job.agent === null || job.agent === agent.id).at(-1)?.id,
  (id) => {
    if (id === undefined) return
    refused.value = null
    settleRefused.value = null
  },
)

/** What the agent has that it should not. */
const leftovers = computed(() => {
  const { old, pending } = left.value
  const said = []
  if (pending?.ownLeft) said.push(texts.ownCopyLeft)
  if (old) said.push(old.version === null ? texts.stillHasEarlier : texts.stillOnVersion(old.version))
  return said
})
const whyLeft = computed(() => {
  if (settling.value !== null) return null
  const { pending, isBehind } = left.value
  // Of no interest once the agent is as it should be.
  if (settleRefused.value && (isBehind || !canSwitch.value)) return settleRefused.value.text
  if (pending?.error) return pending.error
  const last = jobs.value
    .filter((job) =>
      job.agent === null
        ? isBehind && (job.kind === 'update' || job.kind === 'move')
        : job.agent === agent.id && (job.kind === 'settle' || pending !== null),
    )
    .at(-1)
  return last ? whyIn(last) : null
})
/** Only one Try again at a time: a switch that failed has its own. */
const canSettle = computed(
  () =>
    settling.value !== null ||
    left.value.pending !== null ||
    (left.value.old !== null && failure.value === null),
)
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
        :disabled="!canSwitch || blocked || settling !== null"
        :busy="busy"
        @change="turn"
      />
      <span class="min-w-0 text-[13px] break-words" aria-hidden="true">{{ agent.name }}</span>
    </div>
    <p v-if="note" class="text-xs break-words text-fg-2" data-test="plugin-agent-note">
      {{ note }}
    </p>
    <p
      v-if="whyNotMoved && whyNotMoved !== note"
      class="text-xs break-words text-fg-2"
      data-test="plugin-not-moved"
    >
      {{ whyNotMoved }}
    </p>
    <slot />
    <PluginFailure
      v-if="failure"
      :text="texts.pluginChangeFailed(agent.name, failure.why)"
      :busy="busy"
      :retry="
        canSwitch && !blocked && left.pending === null ? () => turn(failure!.on) : undefined
      "
    />
    <p
      v-for="text in leftovers"
      :key="text"
      class="text-xs break-words text-fg-2"
      data-test="plugin-left"
    >
      {{ text }}
    </p>
    <p
      v-if="whyLeft"
      class="text-xs break-words whitespace-pre-line text-error"
      role="alert"
      data-test="plugin-left-why"
    >
      {{ whyLeft }}
    </p>
    <Btn
      v-if="canSettle"
      size="sm"
      class="self-start"
      :class="waitingButton"
      :aria-disabled="settling !== null || blocked || busy || undefined"
      data-test="plugin-settle"
      @click="settle"
    >
      {{ settling ?? texts.tryAgain }}
    </Btn>
  </li>
</template>
