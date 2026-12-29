<script setup lang="ts">
// A plugin a marketplace offers, or one that is installed: Install, or the agents' switches,
// Update when there is a newer one, whether that goes by itself, and Remove, which asks first, under
// the row. The button pressed says what its job does; the row stays in its place whatever becomes of
// the plugin (PluginManager).
// All there is to read about the plugin is behind its "i"; what failed is under the row.
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue'
import { viewAgent } from '../../agentView'
import { useKeptFocus } from '../../keptFocus'
import { failureText, updateFailureText } from '../../pluginFailures'
import {
  agentNameOf,
  canUpdate,
  type Change,
  contentsText,
  hasOwnCopy,
  inAgent,
  isChange,
  isUnfinished,
  jobsOf,
  jobText,
  keyOf,
  pluginFacts,
  pluginNotes,
  type PluginsContext,
  type SwitchHint,
  updateText,
  useAutoUpdate,
  usePluginRequest,
  waitingButton,
  whyNotInstalled,
} from '../../pluginView'
import { installPlugin, type Plugin, removePlugin, setPluginAutoUpdate } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import InfoTip from '../ui/InfoTip.vue'
import AgentNotes from './AgentNotes.vue'
import AgentSwitches from './AgentSwitches.vue'
import AutoUpdate from './AutoUpdate.vue'
import PluginFailure from './PluginFailure.vue'

const { plugin, context } = defineProps<{ plugin: Plugin; context: PluginsContext }>()

const rowEl = useTemplateRef<HTMLElement>('row')
useKeptFocus(rowEl)

const facts = computed(() => pluginFacts(plugin, context))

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
const asked = ref<'install' | 'remove'>('install')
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
/** What the button for `kind` says while that goes on. */
const doingOf = (kind: Change) => (doing.value?.kind === kind ? doing.value.text : null)
/** The same for the last button of the row, which is Install or Remove. */
const doingLast = computed(() => doingOf('install') ?? doingOf('remove'))
/** The user removed it, and that did not work everywhere: only that, or keeping it, is left to do. */
const isHalfRemoved = computed(
  () => plugin.installed && plugin.removing !== null && doing.value?.kind !== 'remove',
)

const {
  on: isAuto,
  busy: autoBusy,
  refused: autoRefused,
  turn: turnAuto,
} = useAutoUpdate(
  () => context,
  () => (plugin.installed && !isHalfRemoved.value ? plugin.autoUpdate : null),
  (on) => setPluginAutoUpdate(context.machine, plugin.name, on),
)

/** One of the agents is brought to what the Hub has. */
const isSettling = computed(() =>
  jobsOf(context, plugin).some((job) => job.kind === 'settle' && isUnfinished(job)),
)
const agents = computed(() => {
  if (!plugin.installed || isHalfRemoved.value) return []
  const isBlocked = doing.value !== null || isSettling.value
  const all = context.followed.state.list?.agents ?? []
  return all.map((agent) => viewAgent(plugin, agent, context, isBlocked))
})
const withNotes = computed(() => agents.value.filter((one) => one.hasNotes))

const whyNot = computed(() => (plugin.installed ? null : whyNotInstalled(plugin, context)))
/** What is behind the "i", but for the description. */
const about = computed(() => {
  const isNewer = plugin.installed && canUpdate(plugin)
  const adds = isNewer ? plugin.update!.addsMcpServers : 0
  const isUnchecked = !plugin.installed && plugin.install === 'unchecked'
  const lines: [test: string, text: string | null][] = [
    ['plugin-contents', contentsText(plugin)],
    ['plugin-newer', plugin.installed ? updateText(plugin) : null],
    ['plugin-newer-mcp', adds > 0 ? texts.newerAddsMcpServers(adds) : null],
    ['plugin-why', whyNot.value],
    ['plugin-unchecked', isUnchecked ? texts.pluginNotChecked : null],
    ...pluginNotes(plugin).map((note): [string, string] => ['plugin-note', note]),
  ]
  return lines.flatMap(([test, text]) => (text ? [{ test, text }] : []))
})
/** Of its agents: why a switch takes no press, or that one has a copy of its own. */
const hints = computed<(SwitchHint & { id: string })[]>(() => {
  if (plugin.installed) {
    return agents.value.flatMap(({ id, hint }) => (hint === null ? [] : [{ id, ...hint }]))
  }
  const all = context.followed.state.list?.agents ?? []
  return all
    .filter(({ id }) => hasOwnCopy(context, id, plugin.name))
    .map(({ id, name }) => ({ id, text: texts.hasOwnCopy(name), isOwnCopy: true }))
})
const hasMore = computed(
  () => !!plugin.description || about.value.length > 0 || hints.value.length > 0,
)

/** Before something is asked for: whether it can be. What was refused before is over then. */
function begin(kind: Change): boolean {
  if (doing.value !== null) return false
  if (kind === 'install' || kind === 'remove') asked.value = kind
  refused.value = null
  context.updates.refused.delete(keyOf(plugin))
  return true
}

function update() {
  if (begin('update')) void context.updates.ask([plugin])
}

function install() {
  if (!begin('install')) return
  void run('install', () => installPlugin(context.machine, plugin.marketplace, plugin.name))
}

function remove() {
  if (!begin('remove')) return
  void run('remove', () => removePlugin(context.machine, plugin.name))
}

const isAsking = ref(false)
// Another page may have changed it: what was asked or refused here is about what it was.
watch(
  [() => plugin.installed, () => plugin.removing !== null],
  () => {
    isAsking.value = false
    context.updates.refused.delete(keyOf(plugin))
  },
)
watch(
  () => plugin.installed,
  () => (refused.value = null),
)
// What was refused is said until something is asked for later: by Update all, or on another page.
watch(
  () => context.updates.asking.has(keyOf(plugin)),
  (isUpdating) => {
    if (isUpdating) refused.value = null
  },
)
watch(
  () => job.value?.id,
  (id) => {
    if (id === undefined) return
    refused.value = null
    context.updates.refused.delete(keyOf(plugin))
  },
)

const removeEl = useTemplateRef<InstanceType<typeof Btn>>('removeButton')
const cancelEl = useTemplateRef<InstanceType<typeof Btn>>('cancel')
async function ask() {
  if (doing.value !== null) return
  isAsking.value = !isAsking.value
  await nextTick()
  cancelEl.value?.$el.focus()
}
async function answer(isYes: boolean) {
  if (isYes && doing.value !== null) return
  isAsking.value = false
  if (isYes) remove()
  await nextTick()
  removeEl.value?.$el.focus()
}

/** The agent has a copy of its own to move, in whose row it is said why that failed. */
function isToldOutside(agent: string): boolean {
  const outside = context.followed.state.outside.get(agent)
  if (outside === undefined || (outside.read !== null && outside.read.error !== null)) return false
  return outside.read === null || hasOwnCopy(context, agent, plugin.name)
}

const jobFailure = computed(() => {
  const failed = job.value
  if (!failed?.error) return null
  const { error, failures, kind } = failed
  // The row says why by itself.
  if (error.code === 'CANT_INSTALL' || error.code === 'NO_AGENTS') return null
  if (error.code === 'SAME_NAME' && plugin.install === 'same_name') return null
  if (kind === 'move' && failures.length === 0) return null
  // Of a project's own: said there. Try again here would turn the Hub's on for all projects.
  if (failed.project) return null
  // Of what an update or a move left undone the agents say why themselves.
  const told = failures.filter(({ agent }) => {
    if (kind === 'move' && isToldOutside(agent)) return false
    return (kind !== 'update' && kind !== 'move') || !inAgent(plugin, agent)?.pending
  })
  if (failures.length > 0 && told.length === 0) return null
  const say = kind === 'move' ? texts.couldntMovePlugin : texts.pluginChangeFailed
  const said =
    told.length > 0
      ? {
          text: told.map((f) => say(agentNameOf(f.agent, context), f.message)).join('\n'),
          detail: null,
        }
      : kind === 'update'
        ? updateFailureText(error, context.machineName)
        : failureText(error, context.machineName, plugin.name)
  if (kind === 'update') return { ...said, retry: canUpdate(plugin) ? update : undefined }
  if (kind === 'remove') return { ...said, retry: remove }
  if (!plugin.installed) return { ...said, retry: kind === 'install' ? install : undefined }
  // It is installed all the same: what is left is to turn it on where that failed.
  const turnOn = () => {
    for (const { agent } of told) context.turns.turn(plugin, agent, true)
  }
  return { ...said, retry: told.length > 0 ? turnOn : undefined }
})
/** Why it did not update itself, unless an update asked for or tried since says how that goes. */
const autoFailure = computed(() => {
  if (!plugin.autoError) return null
  if (job.value?.kind === 'update' || doing.value?.kind === 'update') return null
  return {
    ...updateFailureText(plugin.autoError, context.machineName),
    retry: canUpdate(plugin) ? update : undefined,
  }
})
/** A refused request is later than the job that failed. */
const failure = computed(() => {
  if (refused.value && isHalfRemoved.value) {
    // The line that says so has its own Try again.
    return { ...refused.value, retry: asked.value === 'install' ? install : undefined }
  }
  if (isHalfRemoved.value) return null
  const notUpdated = context.updates.refused.get(keyOf(plugin))
  if (notUpdated && canUpdate(plugin)) return { ...notUpdated, retry: update }
  if (refused.value) {
    return { ...refused.value, retry: asked.value === 'install' ? install : remove }
  }
  return jobFailure.value ?? autoFailure.value
})
</script>

<template>
  <li
    ref="row"
    tabindex="-1"
    class="flex flex-col gap-2 py-2.5 outline-none"
    :aria-label="plugin.name"
    data-test="plugin"
    :data-name="plugin.name"
    :data-marketplace="plugin.marketplace"
  >
    <!-- The last column is as wide in every row, so that the switches are in one place. -->
    <div
      class="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-3 gap-y-2"
      :class="agents.length > 0 && '@min-[640px]:grid-cols-[minmax(0,1fr)_auto_160px] @min-[640px]:gap-x-2.5'"
    >
      <div class="col-start-1 row-start-1 min-w-0">
        <div class="flex items-center gap-1">
          <p class="min-w-0 text-[14px] font-semibold break-words" data-test="plugin-name">
            {{ plugin.name }}
          </p>
          <InfoTip v-if="hasMore" v-slot="{ close }" :label="texts.aboutPlugin(plugin.name)">
            <div class="flex flex-col gap-1.5 break-words">
              <p
                v-if="plugin.description"
                class="whitespace-pre-line text-fg"
                data-test="plugin-description"
              >
                {{ plugin.description }}
              </p>
              <p v-for="line in about" :key="line.text" :data-test="line.test">{{ line.text }}</p>
              <template v-for="hint in hints" :key="hint.id">
                <button
                  v-if="hint.isOwnCopy"
                  type="button"
                  class="max-w-full cursor-pointer self-start rounded text-left break-words text-accent underline focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none"
                  data-test="plugin-own-copy"
                  :data-id="hint.id"
                  @click="(close(), context.showOutside(hint.id))"
                >
                  {{ hint.text }}
                </button>
                <p v-else data-test="plugin-agent-hint" :data-id="hint.id">{{ hint.text }}</p>
              </template>
            </div>
          </InfoTip>
        </div>
        <p class="text-xs break-words text-muted" data-test="plugin-facts">{{ facts }}</p>
        <AutoUpdate
          v-if="isAuto !== null"
          :on="isAuto"
          :busy="autoBusy"
          data-test="plugin-auto-update"
          @change="turnAuto"
        />
      </div>
      <AgentSwitches
        v-if="agents.length > 0"
        class="col-span-2 row-start-2 @min-[640px]:col-span-1 @min-[640px]:col-start-2 @min-[640px]:row-start-1"
        :plugin="plugin"
        :agents="agents"
        :context="context"
      />
      <div class="col-start-2 row-start-1 flex items-center justify-end gap-1.5 @min-[640px]:-col-end-1 @min-[640px]:col-start-auto">
        <Btn
          v-if="plugin.installed && !isHalfRemoved && (canUpdate(plugin) || doingOf('update'))"
          size="sm"
          :class="waitingButton"
          :aria-disabled="doing !== null || undefined"
          data-test="plugin-update"
          @click="update"
        >
          {{ doingOf('update') ?? texts.updatePlugin }}
        </Btn>
        <Btn
          v-if="plugin.installed && !isHalfRemoved"
          ref="removeButton"
          size="sm"
          variant="quiet"
          :class="[waitingButton, !doingLast && 'w-8 justify-center px-0!']"
          :aria-label="doingLast ? undefined : texts.removePluginNamed(plugin.name)"
          :aria-disabled="doing !== null || undefined"
          :aria-expanded="isAsking"
          data-test="plugin-remove"
          @click="ask"
        >
          <template v-if="doingLast">{{ doingLast }}</template>
          <Icon v-else name="trash" />
        </Btn>
        <Btn
          v-else-if="plugin.installed || whyNot === null || doingLast"
          size="sm"
          :class="waitingButton"
          :aria-disabled="doing !== null || undefined"
          data-test="plugin-install"
          @click="install"
        >
          {{ doingLast ?? texts.installPlugin }}
        </Btn>
        <span v-else class="text-[13px] text-muted" data-test="plugin-cant-install">
          {{ texts.cantInstall }}
        </span>
      </div>
    </div>
    <div
      v-if="plugin.installed && isAsking"
      class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
    >
      <p class="text-[13px] break-words" data-test="plugin-remove-text">
        {{ texts.removePluginConfirm(plugin.name, context.machineName) }}
      </p>
      <div class="flex justify-end gap-2">
        <Btn
          ref="cancel"
          size="sm"
          variant="quiet"
          data-test="plugin-cancel-remove"
          @click="answer(false)"
        >
          {{ texts.cancel }}
        </Btn>
        <Btn
          size="sm"
          :class="waitingButton"
          :aria-disabled="doing !== null || undefined"
          data-test="plugin-confirm-remove"
          @click="answer(true)"
        >
          {{ texts.remove }}
        </Btn>
      </div>
    </div>
    <PluginFailure
      v-if="autoRefused"
      :text="autoRefused.text"
      :detail="autoRefused.detail"
      data-test="auto-update-failure"
    />
    <p
      v-if="plugin.updateError && !isHalfRemoved"
      class="text-xs break-words whitespace-pre-line text-error"
      data-test="plugin-update-error"
    >
      {{ texts.couldntCheckForUpdates(plugin.updateError) }}
    </p>
    <PluginFailure
      v-if="isHalfRemoved"
      :text="texts.couldntRemoveEverywhere(plugin.removing!.error)"
      :busy="doing !== null"
      :retry="remove"
      data-test="plugin-half-removed"
    />
    <AgentNotes
      v-if="withNotes.length > 0"
      :plugin="plugin"
      :agents="withNotes"
      :context="context"
    />
    <PluginFailure
      v-if="failure"
      :text="failure.text"
      :detail="failure.detail"
      :busy="doing !== null"
      :retry="failure.retry"
    />
  </li>
</template>
