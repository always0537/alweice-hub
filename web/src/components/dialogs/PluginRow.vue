<script setup lang="ts">
// A plugin a marketplace offers, or one that is installed: Install, or a switch for every agent,
// Update when there is a newer one, and Remove, which asks first, in the row. The button pressed
// says what its job does; the row stays in its place whatever becomes of the plugin
// (PluginManager).
import { computed, ref, useTemplateRef, watch } from 'vue'
import { useKeptFocus } from '../../keptFocus'
import {
  agentNote,
  canUpdate,
  failureText,
  installChoice,
  isUnfinished,
  jobsOf,
  jobText,
  keyOf,
  leftIn,
  type PluginsContext,
  updateFailureText,
  updateText,
  usePluginRequest,
  waitingButton,
} from '../../pluginView'
import { installPlugin, type Plugin, type PluginJob, removePlugin } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import AgentSwitch from './AgentSwitch.vue'
import PluginDescription from './PluginDescription.vue'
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

const newer = computed(() => updateText(plugin))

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

/** What changes the plugin in every agent. */
type Change = 'install' | 'update' | 'remove'
const isChange = (kind: PluginJob['kind']): kind is Change =>
  kind === 'install' || kind === 'update' || kind === 'remove'

/** The last job that changes it. */
const job = computed(() =>
  jobsOf(context, plugin)
    .filter((job) => isChange(job.kind))
    .at(-1),
)
const { busy, refused, run } = usePluginRequest(
  () => context,
  () => plugin.name,
)
/** What was asked for last, but for updates. */
const asked = ref<Change>('install')
/** What goes on with it; `null` when nothing does. */
const doing = computed<{ kind: Change; text: string } | null>(() => {
  const last = job.value
  if (last && isChange(last.kind) && isUnfinished(last)) {
    return { kind: last.kind, text: jobText(last) }
  }
  const text = texts.pluginJob.waiting
  if (context.updates.asking.has(keyOf(plugin))) return { kind: 'update', text }
  return busy.value ? { kind: asked.value, text } : null
})
/** One of the agents is brought to what the Hub has. */
const isSettling = computed(() =>
  jobsOf(context, plugin).some((job) => job.kind === 'settle' && isUnfinished(job)),
)
/** What the button for `kind` says while that goes on. */
const doingOf = (kind: Change) => (doing.value?.kind === kind ? doing.value.text : null)

/** Before something is asked for: whether it can be. What was refused before is over then. */
function begin(kind: Change): boolean {
  if (doing.value !== null) return false
  asked.value = kind
  refused.value = null
  context.updates.refused.delete(keyOf(plugin))
  return true
}

function update() {
  if (begin('update')) void context.updates.ask([plugin])
}

function install() {
  if (!begin('install')) return
  void run(() => installPlugin(context.machine, plugin.marketplace, plugin.name))
}

const asking = ref(false)
// Another page may have changed it: what was asked or refused here is about what it was.
watch(
  () => plugin.installed,
  () => {
    asking.value = false
    refused.value = null
    context.updates.refused.delete(keyOf(plugin))
  },
)

function remove() {
  asking.value = false
  if (!begin('remove')) return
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
  // Of what an update left undone the agents say why themselves.
  const told =
    kind === 'update' ? failures.filter((f) => !leftIn(plugin, f.agent).isBehind) : failures
  if (failures.length > 0 && told.length === 0) return null
  const said =
    told.length > 0
      ? {
          text: told
            .map((f) => texts.pluginChangeFailed(nameOf(f.agent), f.message))
            .join('\n'),
          detail: null,
        }
      : kind === 'update'
        ? updateFailureText(error, context.machineName)
        : failureText(error, context.machineName, plugin.name)
  if (kind === 'update') return { ...said, retry: canUpdate(plugin) ? update : undefined }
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
const failure = computed(() => {
  const notUpdated = context.updates.refused.get(keyOf(plugin))
  if (notUpdated && canUpdate(plugin)) return { ...notUpdated, retry: update }
  if (refused.value) {
    return { ...refused.value, retry: asked.value === 'remove' ? remove : install }
  }
  return jobFailure.value
})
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
        {{ doing && doing.kind !== 'update' ? doing.text : texts.remove }}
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
        {{ doing?.text ?? texts.installPlugin }}
      </Btn>
      <span v-else-if="doing" class="text-[13px] text-muted" data-test="plugin-doing">
        {{ doing.text }}
      </span>
    </div>
    <div
      v-if="newer || doingOf('update')"
      class="flex flex-wrap items-center gap-x-3 gap-y-1.5"
    >
      <p v-if="newer" class="min-w-0 text-xs break-words text-fg-2" data-test="plugin-newer">
        {{ newer }}
      </p>
      <Btn
        v-if="canUpdate(plugin) || doingOf('update')"
        size="sm"
        :class="waitingButton"
        :aria-disabled="doing !== null || undefined"
        data-test="plugin-update"
        @click="update"
      >
        {{ doingOf('update') ?? texts.updatePlugin }}
      </Btn>
    </div>
    <p
      v-if="canUpdate(plugin) && plugin.update!.addsMcpServers > 0"
      class="text-xs text-fg-2"
      data-test="plugin-newer-mcp"
    >
      {{ texts.newerAddsMcpServers(plugin.update!.addsMcpServers) }}
    </p>
    <p
      v-if="plugin.updateError"
      class="text-xs break-words whitespace-pre-line text-error"
      data-test="plugin-update-error"
    >
      {{ texts.couldntCheckForUpdates(plugin.updateError) }}
    </p>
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
    <PluginDescription v-if="plugin.description" :text="plugin.description" />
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
        :blocked="doing !== null || isSettling"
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
