<script setup lang="ts">
// The title row of a machine in the sidebar (PRD-33): a button that collapses and opens it, with
// the chevron, the machine's name and, for another machine, how the core's connection to it is;
// while collapsed, how many conversations it holds and the status that most needs you. Another
// machine's row ends with + to start a conversation there, disabled while it is offline or its
// Hub's version does not match. Below the name, while it is offline: why, Reconnect, and the fix
// the core offers (it opens the machines dialog at that fix); while its version does not match:
// both versions, with the update that brings them together (PRD-35; a newer version alone is not
// shown here, PRD decision 8). While its Hub updates, Updating… takes the place of its state, and
// it waits with no Reconnect, fix or +. This machine's row has its name alone: it is always there,
// and the + at the top of the sidebar starts a conversation on it.
import { computed, ref, watch } from 'vue'
import { ApiError, connectMachine, type MachineId, type MachineView } from '../../api'
import { machinesState } from '../../machines'
import type { SessionStatus } from '../../sessions'
import { texts } from '../../texts'
import { openMachines, openNewConversation, type MachinesOpts } from '../../ui'
import {
  canUpdate,
  canUpdateLocalFor,
  localUpdateBlocked,
  machineUpdating,
  remoteUpdateBlocked,
  type UpdatePlan,
} from '../../update'
import UpdateConfirm from '../dialogs/UpdateConfirm.vue'
import Icon from '../ui/Icon.vue'
import StatusMark from '../ui/StatusMark.vue'

const { machine, view, collapsed } = defineProps<{
  machine: MachineId
  /** The machine as listed; `null` for this one. */
  view: MachineView | null
  collapsed: boolean
  count: number
  /** The status shown while collapsed; `null` for none. */
  worst: SessionStatus | null
}>()
const emit = defineEmits<{ toggle: [] }>()

const name = computed(() => view?.name ?? texts.localMachine)
const offline = computed(() => view?.state === 'offline')
const incompatible = computed(() => view !== null && !view.compatible)
const updating = computed(() => view !== null && machineUpdating(machinesState, view.id))
// Only while the versions do not match: the machines dialog has every other update.
const canUpdateIt = computed(
  () => view !== null && incompatible.value && canUpdate(machinesState, view),
)
const canUpdateLocal = computed(
  () => view !== null && incompatible.value && canUpdateLocalFor(machinesState, view),
)
const remoteBlocked = computed(() => remoteUpdateBlocked(machinesState))
const localBlocked = computed(() => localUpdateBlocked(machinesState))
/** The update asked about; the question is open while it is set. */
const asking = ref<UpdatePlan | null>(null)
const reason = computed(() =>
  offline.value && view?.reason ? (texts.machineReason[view.reason] ?? null) : null,
)
const incompatibleText = computed(() =>
  texts.machineIncompatible(
    machinesState.localVersion ?? texts.versionUnknown,
    view?.remoteVersion ?? texts.versionUnknown,
  ),
)

type Fix = NonNullable<MachinesOpts['action']>
const FIXES: [Fix, string][] = [
  ['password', texts.enterPassword],
  ['redeploy', texts.redeploy],
  ['accept_host_key', texts.checkHostKey],
  ['trust_build', texts.trustBuild],
]
/** The first fix the core offers, with its button's text. */
const fix = computed(() => FIXES.find(([action]) => view?.actions.includes(action)) ?? null)

const reconnecting = ref(false)
const error = ref('')
// A new state says how the last try went; its refusal is old news.
watch(
  () => view?.state,
  () => (error.value = ''),
)

async function reconnect() {
  if (reconnecting.value) return
  reconnecting.value = true
  error.value = ''
  try {
    await connectMachine(machine)
  } catch (e) {
    // Unreachable and signed out are shown by the app.
    if (e instanceof ApiError) error.value = e.message
  } finally {
    reconnecting.value = false
  }
}

const smallBtn =
  'h-6 shrink-0 rounded-md border border-rail-line px-2 text-[11.5px] font-medium text-rail-fg hover:bg-rail-raise disabled:cursor-not-allowed disabled:text-rail-faint'
</script>

<template>
  <div class="group/row" :data-machine="machine" data-test="rail-machine-row">
    <div class="flex h-8 items-center pr-1 text-[13px] font-semibold text-rail-fg">
      <button
        type="button"
        class="flex h-full min-w-0 flex-1 items-center gap-1.5 rounded-md pl-1 text-left hover:bg-rail-raise"
        :aria-expanded="!collapsed"
        :aria-label="collapsed ? texts.expandMachine(name) : texts.collapseMachine(name)"
        data-test="rail-machine-toggle"
        @click="emit('toggle')"
      >
        <Icon
          name="chevron"
          :size="11"
          class="shrink-0 text-rail-faint transition-transform duration-150 motion-reduce:transition-none"
          :class="collapsed ? '' : 'rotate-90'"
        />
        <Icon name="server" :size="14" class="shrink-0 text-rail-faint" />
        <span class="min-w-0 truncate" data-test="rail-machine-name">{{ name }}</span>
        <span
          v-if="view"
          class="shrink-0 text-[11.5px] font-normal"
          :class="view.state === 'offline' ? 'text-error' : 'text-rail-faint'"
          :data-state="view.state"
          :data-updating="updating || undefined"
          data-test="rail-machine-state"
          >{{ updating ? texts.machineUpdating : texts.machineState[view.state] }}</span
        >
        <template v-if="collapsed">
          <span
            class="shrink-0 font-mono text-[11px] font-normal text-rail-faint"
            data-test="rail-machine-count"
            >{{ count }}</span
          >
          <StatusMark v-if="worst" :status="worst" data-test="rail-machine-worst" />
        </template>
      </button>
      <button
        v-if="view"
        type="button"
        class="grid size-6 shrink-0 place-items-center rounded-md text-rail-muted hover:bg-rail-raise hover:text-rail-fg disabled:cursor-not-allowed disabled:text-rail-faint disabled:hover:bg-transparent"
        :aria-label="texts.newConversationOn(name)"
        :data-tip="texts.newConversationOn(name)"
        :disabled="offline || incompatible || updating"
        data-test="rail-machine-new"
        @click="openNewConversation({ machine })"
      >
        <Icon name="plus" :size="14" />
      </button>
    </div>
    <div
      v-if="view && (reason || incompatible || (!updating && (offline || fix)))"
      class="flex flex-wrap items-center gap-1.5 pb-1 pl-6 text-[11.5px] text-rail-muted"
    >
      <span v-if="reason" data-test="rail-machine-reason">{{ reason }}</span>
      <span v-if="incompatible" data-test="rail-machine-incompatible">{{ incompatibleText }}</span>
      <button
        v-if="canUpdateIt"
        type="button"
        :class="smallBtn"
        :disabled="remoteBlocked !== null"
        :data-tip="remoteBlocked ?? undefined"
        data-test="rail-machine-update"
        @click="asking = { local: false, machines: [machine] }"
      >
        {{ texts.update }}
      </button>
      <button
        v-if="canUpdateLocal"
        type="button"
        :class="smallBtn"
        :disabled="localBlocked !== null"
        :data-tip="localBlocked ?? undefined"
        data-test="rail-machine-update-local"
        @click="asking = { local: true, machines: [] }"
      >
        {{ texts.updateLocal }}
      </button>
      <button
        v-if="offline && !updating"
        type="button"
        :class="smallBtn"
        :disabled="reconnecting"
        data-test="rail-machine-reconnect"
        @click="reconnect"
      >
        {{ texts.reconnect }}
      </button>
      <button
        v-if="fix && !updating"
        type="button"
        :class="smallBtn"
        data-test="rail-machine-fix"
        @click="openMachines({ machine, action: fix[0] })"
      >
        {{ fix[1] }}
      </button>
    </div>
    <p
      v-if="error"
      class="pb-1 pl-6 text-[11.5px] text-error"
      role="alert"
      data-test="rail-machine-reconnect-error"
    >
      {{ error }}
    </p>
    <UpdateConfirm v-if="asking" :plan="asking" @close="asking = null" />
  </div>
</template>
