<script setup lang="ts">
// What the files panel holds (PRD-37 C5): the bar at its top, a notice when the machine cannot
// be read or the root cannot be opened, and the tree, the one part that scrolls. The notices sit
// outside the tree: one coming or going changes the tree's height, never its scroll position.
//
// Another machine offline or with a Hub that does not match keeps the tree read before, greyed
// (decision 34); one whose Hub has no file routes says to update it in Machines (decision 19).
import { computed, ref, watch } from 'vue'
import { filesSupport } from '../../files/api'
import { panelState } from '../../files/panel'
import { pathKey } from '../../files/path'
import { loadFolder, MACHINE_CODES, rowsOf, treeState } from '../../files/tree'
import { machineOf, machinesState } from '../../machines'
import { texts } from '../../texts'
import {
  canUpdate,
  canUpdateLocalFor,
  localUpdateBlocked,
  remoteUpdateBlocked,
  type UpdatePlan,
} from '../../update'
import UpdateConfirm from '../dialogs/UpdateConfirm.vue'
import FileTree from './FileTree.vue'
import PanelBar from './PanelBar.vue'

const loc = computed(() => panelState.location)
const machine = computed(() => loc.value?.machine ?? 'local')
const view = computed(() => (machine.value === 'local' ? null : machineOf(machine.value)))
const name = computed(() => view.value?.name ?? machine.value)

const root = computed(() => {
  const l = loc.value
  if (!l || treeState.machine !== l.machine) return undefined
  return treeState.folders.get(pathKey(l.machine, l.root))
})
const rootCode = computed(() => (root.value?.status === 'error' ? root.value.code : null))
const hasTree = computed(() => root.value?.status === 'ready')

const support = computed(() => filesSupport(machine.value))

/** What the machine's state says instead of the folder; `null` when the folder is read. */
const notice = computed<'offline' | 'incompatible' | 'outdated' | null>(() => {
  const v = view.value
  if (machine.value === 'local') return null
  if ((v && v.state !== 'connected') || rootCode.value === 'MACHINE_OFFLINE') return 'offline'
  if ((v && v.compatible === false) || rootCode.value === 'MACHINE_INCOMPATIBLE') {
    return 'incompatible'
  }
  if (support.value === 'outdated' || rootCode.value === 'NOT_FOUND') return 'outdated'
  return null
})

const stale = computed(() => notice.value !== null)

const offlineText = computed(() =>
  hasTree.value ? texts.filesOfflineStale(name.value) : texts.filesOffline(name.value),
)
const incompatibleText = computed(() =>
  texts.machineIncompatible(
    machinesState.localVersion ?? texts.versionUnknown,
    view.value?.remoteVersion ?? texts.versionUnknown,
  ),
)
const outdatedText = computed(() =>
  texts.filesOutdated(name.value, view.value?.remoteVersion ?? texts.versionUnknown),
)

// The updates that bring the versions together, as the machine's row in the sidebar offers.
const canUpdateIt = computed(() => view.value !== null && canUpdate(machinesState, view.value))
const canUpdateLocal = computed(
  () => view.value !== null && canUpdateLocalFor(machinesState, view.value),
)
const remoteBlocked = computed(() => remoteUpdateBlocked(machinesState))
const localBlocked = computed(() => localUpdateBlocked(machinesState))
/** The update asked about; the question is open while it is set. */
const asking = ref<UpdatePlan | null>(null)

/** Why a path typed could not be opened; gone once the panel moves. */
const typedError = ref<string | null>(null)
watch(
  () => loc.value && [loc.value.machine, loc.value.root, ...loc.value.expanded].join('\u0000'),
  () => (typedError.value = null),
)

/** The root's own error, when it is about the folder and not the machine. */
const rootError = computed(() => {
  const r = root.value
  if (r?.status !== 'error') return null
  if (MACHINE_CODES.has(r.code) && r.code !== 'MACHINE_UNREACHABLE') return null
  return r
})

const rows = computed(() => {
  const l = loc.value
  if (!l) return []
  if (hasTree.value) return rowsOf(l)
  if (root.value?.status === 'error' || notice.value !== null) return []
  return rowsOf(l)
})

function retry() {
  const l = loc.value
  if (l) void loadFolder(l.machine, l.root)
}

const notePlace = 'shrink-0 border-b border-line px-3 py-2 text-[12.5px]'
const smallBtn =
  'h-6 shrink-0 rounded-md border border-line px-2 text-[11.5px] font-medium text-fg hover:bg-sunken disabled:cursor-not-allowed disabled:text-faint'
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="file-panel">
    <PanelBar @fail="typedError = $event" />
    <p
      v-if="notice === 'offline'"
      role="status"
      :class="[notePlace, 'text-muted']"
      data-test="panel-offline"
    >
      {{ offlineText }}
    </p>
    <div
      v-else-if="notice === 'incompatible'"
      role="status"
      :class="[notePlace, 'flex flex-wrap items-center gap-1.5 text-muted']"
      data-test="panel-incompatible"
    >
      <span>{{ incompatibleText }}</span>
      <button
        v-if="canUpdateIt"
        type="button"
        :class="smallBtn"
        :disabled="remoteBlocked !== null"
        :data-tip="remoteBlocked ?? undefined"
        data-test="panel-update"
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
        data-test="panel-update-local"
        @click="asking = { local: true, machines: [] }"
      >
        {{ texts.updateLocal }}
      </button>
    </div>
    <p
      v-else-if="notice === 'outdated'"
      role="status"
      :class="[notePlace, 'text-muted']"
      data-test="panel-outdated"
    >
      {{ outdatedText }}
    </p>
    <div
      v-if="typedError ?? rootError"
      role="alert"
      :class="[notePlace, 'flex flex-wrap items-center gap-1.5 text-error']"
      data-test="panel-error"
    >
      <span>{{ typedError ?? rootError?.message }}</span>
      <button
        v-if="typedError === null && rootError?.retry"
        type="button"
        :class="smallBtn"
        data-test="panel-retry"
        @click="retry"
      >
        {{ texts.retry }}
      </button>
    </div>
    <p v-if="loc === null" class="p-3 text-[13px] text-muted" data-test="tree-loading">
      {{ texts.loading }}
    </p>
    <FileTree v-else :rows="rows" :machine="machine" :stale="stale && hasTree" />
    <UpdateConfirm v-if="asking" :plan="asking" @close="asking = null" />
  </div>
</template>
