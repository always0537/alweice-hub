<script setup lang="ts">
// A plugin a marketplace offers, or one that is installed: Install, or a switch for every agent
// and Remove, which asks first, in the row. The button pressed says what its job does; the row
// stays in its place whatever becomes of the plugin (PluginManager).
import { computed, ref, useTemplateRef, watch } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import {
  agentNote,
  failureText,
  installChoice,
  isUnfinished,
  jobText,
  pluginKey,
  type PluginsContext,
  usePluginRequest,
  waitingButton,
} from '../../pluginView'
import { installPlugin, type Plugin, removePlugin } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import AgentSwitch from './AgentSwitch.vue'
import PluginFailure from './PluginFailure.vue'

const { plugin, context } = defineProps<{ plugin: Plugin; context: PluginsContext }>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const agents = computed(() => context.followed.state.list?.agents ?? [])

/** The version and what is in it, as far as that is known. */
const facts = computed(() =>
  [
    plugin.version,
    plugin.skills ? texts.pluginSkills(plugin.skills) : null,
    plugin.mcpServers ? texts.pluginMcpServers(plugin.mcpServers) : null,
  ]
    .filter((fact) => fact !== null)
    .join(' · '),
)

/** `null` when it is installed: `install` is then about the marketplace's, not about this one. */
const choice = computed(() => (plugin.installed ? null : installChoice(plugin, agents.value)))
const isWhy = computed(() => choice.value?.button === 'disabled')
const notes = computed(() =>
  plugin.installed
    ? []
    : agents.value
        .map((agent) => ({ id: agent.id, text: agentNote(plugin, agent, isWhy.value) }))
        .filter((note) => note.text !== null),
)

/** The last job that installs or removes it. */
const job = computed(() => {
  const key = pluginKey(plugin.marketplace, plugin.name)
  return context.followed.state.jobs
    .filter((job) => job.kind === 'install' || job.kind === 'remove')
    .filter((job) => pluginKey(job.marketplace, job.plugin) === key)
    .at(-1)
})
const { busy, refused, run } = usePluginRequest(
  () => context,
  () => plugin.name,
)
/** What goes on with it; `null` when nothing does. */
const doing = computed(() => {
  if (job.value && isUnfinished(job.value)) return jobText(job.value)
  return busy.value ? texts.pluginJob.waiting : null
})

/** What was asked for last: a refused one is tried again as it was. */
let asked = install

function install() {
  if (doing.value !== null) return
  asked = install
  void run(() => installPlugin(context.machine, plugin.marketplace, plugin.name))
}

const asking = ref(false)
// Another page may have changed it: what was asked or refused here is about what it was.
watch(
  () => plugin.installed,
  () => {
    asking.value = false
    refused.value = null
  },
)

function remove() {
  asking.value = false
  if (doing.value !== null) return
  asked = remove
  void run(() => removePlugin(context.machine, plugin.name))
}

const switches = useTemplateRef<InstanceType<typeof AgentSwitch>[]>('switches')

const nameOf = (agent: string) => agents.value.find((a) => a.id === agent)?.name ?? agent

const jobFailure = computed(() => {
  const failed = job.value
  if (!failed?.error) return null
  const { error, failures, kind } = failed
  // The row says why by itself.
  if (error.code === 'CANT_INSTALL' || error.code === 'NO_AGENTS') return null
  if (error.code === 'SAME_NAME' && plugin.install === 'same_name') return null
  const said =
    failures.length > 0
      ? {
          text: failures
            .map((f) => texts.pluginChangeFailed(nameOf(f.agent), f.message))
            .join('\n'),
          detail: null,
        }
      : failureText(error, context.machineName, plugin.name)
  if (kind === 'remove') return { ...said, retry: remove }
  if (!plugin.installed) return { ...said, retry: install }
  // It is installed all the same: what is left is to turn it on where that failed.
  const turnOn = () => {
    for (const one of switches.value ?? []) {
      if (failures.some((f) => f.agent === one.agent)) one.turn(true)
    }
  }
  return { ...said, retry: failures.length > 0 ? turnOn : undefined }
})
/** A refused request is later than the job that failed. */
const failure = computed(() =>
  refused.value ? { ...refused.value, retry: asked } : jobFailure.value,
)
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex flex-col gap-2 px-3.5 py-2.5 outline-none"
    :aria-label="plugin.name"
    data-test="plugin"
    :data-name="plugin.name"
    :data-marketplace="plugin.marketplace"
  >
    <div class="flex items-start gap-3">
      <div class="min-w-0 flex-1">
        <p class="text-[14px] font-medium break-words" data-test="plugin-name">{{ plugin.name }}</p>
        <p v-if="facts" class="text-xs break-words text-muted" data-test="plugin-facts">
          {{ facts }}
        </p>
        <p
          v-if="choice && plugin.install === 'unchecked'"
          class="text-xs text-muted"
          data-test="plugin-unchecked"
        >
          {{ texts.pluginNotChecked }}
        </p>
      </div>
      <Btn
        v-if="plugin.installed && !asking"
        size="sm"
        variant="quiet"
        :class="waitingButton"
        :aria-disabled="doing !== null || undefined"
        data-test="plugin-remove"
        @click="doing === null && (asking = true)"
      >
        {{ doing ?? texts.remove }}
      </Btn>
      <Btn
        v-else-if="choice && choice.button !== 'none'"
        size="sm"
        :class="waitingButton"
        :disabled="choice.button === 'disabled'"
        :aria-disabled="doing !== null || undefined"
        data-test="plugin-install"
        @click="install"
      >
        {{ doing ?? texts.installPlugin }}
      </Btn>
      <span v-else-if="doing" class="text-[13px] text-muted" data-test="plugin-doing">
        {{ doing }}
      </span>
    </div>
    <div
      v-if="plugin.installed && asking"
      class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
    >
      <p class="text-[13px] break-words" data-test="plugin-remove-text">
        {{ texts.removePluginConfirm(plugin.name, context.machineName) }}
      </p>
      <div class="flex justify-end gap-2">
        <Btn size="sm" variant="quiet" data-test="plugin-cancel-remove" @click="asking = false">
          {{ texts.cancel }}
        </Btn>
        <Btn size="sm" data-test="plugin-confirm-remove" @click="remove">{{ texts.remove }}</Btn>
      </div>
    </div>
    <p
      v-if="plugin.description"
      class="text-[13px] break-words whitespace-pre-line text-fg-2"
      data-test="plugin-description"
    >
      {{ plugin.description }}
    </p>
    <p v-if="plugin.claudeOnlyText" class="text-xs text-muted" data-test="plugin-note">
      {{ texts.pluginClaudeOnly }}
    </p>
    <p v-if="plugin.mcpServers" class="text-xs text-muted" data-test="plugin-note">
      {{ texts.pluginMcpSignIn }}
    </p>
    <p v-if="choice?.why" class="text-xs break-words text-fg-2" data-test="plugin-why">
      {{ choice.why }}
    </p>
    <p
      v-for="note in notes"
      :key="note.id"
      class="text-xs break-words text-fg-2"
      data-test="plugin-agent-note"
    >
      {{ note.text }}
    </p>
    <ul v-if="plugin.installed && agents.length > 0" class="flex flex-col gap-2">
      <AgentSwitch
        v-for="agent in agents"
        ref="switches"
        :key="agent.id"
        :plugin="plugin"
        :agent="agent"
        :context="context"
        :blocked="doing !== null"
      />
    </ul>
    <PluginFailure
      v-if="failure"
      :text="failure.text"
      :detail="failure.detail"
      :busy="doing !== null"
      :retry="failure.retry"
    />
  </li>
</template>
