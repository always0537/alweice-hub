<script setup lang="ts">
// A plugin a marketplace offers, or one that is installed: Install, or a switch for every agent,
// Update when there is a newer one, and Remove; Move to Hub where agents have a copy of the user's
// own. Removing and moving ask first, in the row. The button pressed says what its job does; the
// row stays in its place whatever becomes of the plugin (PluginManager).
import {
  type ComponentPublicInstance,
  computed,
  nextTick,
  ref,
  shallowRef,
  useTemplateRef,
  watch,
} from 'vue'
import { useKeptFocus } from '../../keptFocus'
import {
  agentNote,
  canMove,
  canUpdate,
  type Change,
  failureText,
  installChoice,
  isChange,
  isUnfinished,
  jobsOf,
  jobText,
  keyOf,
  leftIn,
  marketplaceNameOf,
  type PluginsContext,
  updateFailureText,
  updateText,
  usePluginRequest,
  waitingButton,
  whyNotMoved,
} from '../../pluginView'
import {
  installPlugin,
  movePlugin,
  type Plugin,
  removePlugin,
} from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import AgentSwitch from './AgentSwitch.vue'
import MarketplaceTag from './MarketplaceTag.vue'
import MoveConfirm from './MoveConfirm.vue'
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

/** The agents whose own copy the Hub's can take the place of. */
const movable = computed(() => (plugin.move?.agents ?? []).filter(canMove).map((own) => own.id))
/** By agent, why its own copy stays: said in the row only while there is nothing to move. */
const unmoved = computed(() => {
  const own = movable.value.length === 0 ? (plugin.move?.agents ?? []) : []
  return new Map(own.map((one) => [one.id, whyNotMoved(one, context)]))
})
const notes = computed(() =>
  plugin.installed
    ? []
    : agents.value
        .map((agent) => ({
          id: agent.id,
          text: agentNote(plugin, agent, isWhy.value),
          why: unmoved.value.get(agent.id) ?? null,
        }))
        .filter(({ id, text, why }) => text !== null || why !== null || id === movable.value[0]),
)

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
/** The same for the button at the top, which is Install or Remove. */
const doingOnTop = computed(() => doingOf('install') ?? doingOf('remove'))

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

/** What is to be confirmed first. */
const asking = ref<'remove' | 'move' | null>(null)
/** The last move asked for here, and its job once there is one: that does not name the agents. */
const moved = shallowRef<{ agents: string[]; job: string | null } | null>(null)
// Another page may have changed it: what was asked or refused here is about what it was.
watch(
  () => plugin.installed,
  () => {
    asking.value = null
    refused.value = null
    moved.value = null
    context.updates.refused.delete(keyOf(plugin))
  },
)
// What was refused is said until something is asked for later: by Update all, or on another page.
watch(
  () => context.updates.asking.has(keyOf(plugin)),
  (isAsking) => {
    if (isAsking) refused.value = null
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
watch(
  () => movable.value.length === 0,
  (isNone) => {
    if (isNone && asking.value === 'move') asking.value = null
  },
)

function ask(what: 'remove' | 'move') {
  if (doing.value === null) asking.value = what
}

function remove() {
  if (!begin('remove')) return
  asking.value = null
  void run(() => removePlugin(context.machine, plugin.name))
}

function move(agents: string[]) {
  if (!begin('move')) return
  asking.value = null
  moved.value = { agents, job: null }
  void run(async () => {
    const job = await movePlugin(context.machine, plugin.marketplace, plugin.name, agents)
    moved.value = { agents, job }
    return job
  })
}

/** Moves it in those of `agents` where that is still possible, which was agreed to before. */
function moveAgain(agents: string[]): (() => void) | undefined {
  const left = agents.filter((id) => movable.value.includes(id))
  return left.length > 0 ? () => move(left) : undefined
}

let moveButton: HTMLElement | null = null
const holdMoveButton = (button: Element | ComponentPublicInstance | null) => {
  moveButton = (button as ComponentPublicInstance | null)?.$el ?? null
}
/** After `done` has closed what was asked, the button is there again, unless it is of no use. */
async function backToMoveButton(done: () => void) {
  done()
  await nextTick()
  moveButton?.focus()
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
  // Of what an update or a move left undone the agents say why themselves.
  const told =
    kind === 'update' || kind === 'move'
      ? failures.filter((f) => !leftIn(plugin, f.agent).isBehind)
      : failures
  if (failures.length > 0 && told.length === 0) return null
  const said =
    told.length > 0
      ? {
          text: told
            .map((f) => (kind === 'move' ? texts.couldntMovePlugin : texts.pluginChangeFailed)(
              nameOf(f.agent),
              f.message,
            ))
            .join('\n'),
          detail: null,
        }
      : kind === 'update'
        ? updateFailureText(error, context.machineName)
        : failureText(error, context.machineName, plugin.name)
  if (kind === 'update') return { ...said, retry: canUpdate(plugin) ? update : undefined }
  if (kind === 'remove') return { ...said, retry: remove }
  if (kind === 'move') {
    if (told.length > 0) return { ...said, retry: moveAgain(told.map((f) => f.agent)) }
    if (moved.value?.job === failed.id) return { ...said, retry: moveAgain(moved.value.agents) }
    // Asked for elsewhere: nobody has agreed here.
    return { ...said, retry: movable.value.length > 0 ? () => ask('move') : undefined }
  }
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
    const again = { install, update, remove, move: moveAgain(moved.value?.agents ?? []) }
    return { ...refused.value, retry: again[asked.value] }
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
        <div class="flex flex-wrap items-baseline gap-x-2 gap-y-1">
          <p class="min-w-0 text-[14px] font-medium break-words" data-test="plugin-name">
            {{ plugin.name }}
          </p>
          <MarketplaceTag :name="marketplaceNameOf(plugin, context)" />
        </div>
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
        v-if="plugin.installed && asking !== 'remove'"
        size="sm"
        variant="quiet"
        :class="waitingButton"
        :aria-disabled="doing !== null || undefined"
        data-test="plugin-remove"
        @click="ask('remove')"
      >
        {{ doingOnTop ?? texts.remove }}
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
        {{ doingOnTop ?? texts.installPlugin }}
      </Btn>
      <span v-else-if="doingOnTop" class="text-[13px] text-muted" data-test="plugin-doing">
        {{ doingOnTop }}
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
      v-if="plugin.installed && asking === 'remove'"
      class="flex flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
    >
      <p class="text-[13px] break-words" data-test="plugin-remove-text">
        {{ texts.removePluginConfirm(plugin.name, context.machineName) }}
      </p>
      <div class="flex justify-end gap-2">
        <Btn size="sm" variant="quiet" data-test="plugin-cancel-remove" @click="asking = null">
          {{ texts.cancel }}
        </Btn>
        <Btn
          size="sm"
          :class="waitingButton"
          :aria-disabled="doing !== null || undefined"
          data-test="plugin-confirm-remove"
          @click="remove"
        >
          {{ texts.remove }}
        </Btn>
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
    <div
      v-for="note in notes"
      :key="note.id"
      class="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs text-fg-2"
    >
      <p v-if="note.text" class="min-w-0 break-words" data-test="plugin-agent-note">
        {{ note.text }}
      </p>
      <p v-if="note.why" class="w-full break-words" data-test="plugin-not-moved">{{ note.why }}</p>
      <Btn
        v-if="note.id === movable[0] && asking !== 'move'"
        :ref="holdMoveButton"
        size="sm"
        :class="waitingButton"
        :aria-disabled="doing !== null || undefined"
        data-test="plugin-move"
        @click="ask('move')"
      >
        {{ doingOf('move') ?? texts.moveToHub }}
      </Btn>
    </div>
    <ul v-if="plugin.installed && agents.length > 0" class="flex flex-col gap-2">
      <AgentSwitch
        v-for="agent in agents"
        ref="switches"
        :key="agent.id"
        :plugin="plugin"
        :agent="agent"
        :context="context"
        :blocked="doing !== null || isSettling"
        :why-not-moved="unmoved.get(agent.id)"
      >
        <Btn
          v-if="agent.id === movable[0] && asking !== 'move'"
          :ref="holdMoveButton"
          size="sm"
          class="self-start"
          :class="waitingButton"
          :aria-disabled="doing !== null || undefined"
          data-test="plugin-move"
          @click="ask('move')"
        >
          {{ doingOf('move') ?? texts.moveToHub }}
        </Btn>
      </AgentSwitch>
    </ul>
    <p
      v-if="doingOf('move') && movable.length === 0"
      class="text-xs text-muted"
      data-test="plugin-moving"
    >
      {{ doingOf('move') }}
    </p>
    <MoveConfirm
      v-if="plugin.move && asking === 'move'"
      :name="plugin.name"
      :move="plugin.move"
      :context="context"
      :busy="doing !== null"
      @cancel="backToMoveButton(() => (asking = null))"
      @move="(agents) => backToMoveButton(() => move(agents))"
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
