<script setup lang="ts">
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
  machineInstalling,
  remoteUpdateBlocked,
  waitOf,
  type UpdatePlan,
} from '../../update'
import UpdateConfirm from '../dialogs/UpdateConfirm.vue'
import Icon from '../ui/Icon.vue'
import StatusMark from '../ui/StatusMark.vue'

const { machine, view, collapsed } = defineProps<{
  machine: MachineId
  view: MachineView | null
  collapsed: boolean
  count: number
  worst: SessionStatus | null
}>()
const emit = defineEmits<{ toggle: [] }>()

const name = computed(() => view?.name ?? texts.localMachine)
const offline = computed(() => view?.state === 'offline')
const incompatible = computed(() => view !== null && !view.compatible)
const updating = computed(() => view !== null && machineInstalling(machinesState, view.id))
const isWaiting = computed(() => waitOf(machinesState, machine) !== null)
const canUpdateIt = computed(
  () => view !== null && incompatible.value && canUpdate(machinesState, view),
)
const canUpdateLocal = computed(
  () => view !== null && incompatible.value && canUpdateLocalFor(machinesState, view),
)
const remoteBlocked = computed(() => remoteUpdateBlocked(machinesState))
const localBlocked = computed(() => localUpdateBlocked(machinesState))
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
const fix = computed(() => FIXES.find(([action]) => view?.actions.includes(action)) ?? null)

const reconnecting = ref(false)
const error = ref('')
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
          v-if="view && !isWaiting"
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
        v-if="isWaiting"
        type="button"
        class="h-6 shrink-0 rounded-md px-1.5 text-[11.5px] font-medium text-rail-fg underline underline-offset-2 hover:bg-rail-raise"
        data-test="rail-machine-waiting"
        @click="openMachines({ machine })"
      >
        {{ texts.waitingToUpdate }}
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
