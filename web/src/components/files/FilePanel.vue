<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import type { MachineId } from '../../api'
import { filesSupport, type StatItem } from '../../files/api'
import { panelReady } from '../../files/panel'
import { type Pane, providePane, toggleExpanded } from '../../files/panes'
import { paneShown, severalPanes } from '../../files/extraPanes'
import { transfersView } from '../../files/transfersView'
import { trashOpen } from '../../files/trashView'
import { joinPath, parentOf, pathKey } from '../../files/path'
import { watchStat, type WatchChange } from '../../files/watch'
import {
  folderOf,
  loadFolder,
  MACHINE_CODES,
  refreshFolder,
  rowsOf,
  type FolderState,
} from '../../files/tree'
import { machineOf, machinesState } from '../../machines'
import { texts } from '../../texts'
import { isViewShown, rightView } from '../../workspace/rightView'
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
import PanelFooter from './PanelFooter.vue'
import TransfersView from './TransfersView.vue'
import TrashView from './TrashView.vue'

const { pane } = defineProps<{ pane: Pane }>()
providePane(pane)

const loc = computed(() => pane.location)
const machine = computed(() => loc.value?.machine ?? 'local')
const view = computed(() => (machine.value === 'local' ? null : machineOf(machine.value)))
const name = computed(() => view.value?.name ?? machine.value)

const root = computed(() => {
  const l = loc.value
  return l ? folderOf(l.machine, l.root) : undefined
})
const rootCode = computed(() => (root.value?.status === 'error' ? root.value.code : null))
const hasTree = computed(() => root.value?.status === 'ready')

const support = computed(() => filesSupport(machine.value))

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

const canUpdateIt = computed(() => view.value !== null && canUpdate(machinesState, view.value))
const canUpdateLocal = computed(
  () => view.value !== null && canUpdateLocalFor(machinesState, view.value),
)
const remoteBlocked = computed(() => remoteUpdateBlocked(machinesState))
const localBlocked = computed(() => localUpdateBlocked(machinesState))
const asking = ref<UpdatePlan | null>(null)

const typedError = ref<string | null>(null)
watch(
  () => loc.value && [loc.value.machine, loc.value.root, ...loc.value.expanded].join('\u0000'),
  () => (typedError.value = null),
)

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

const watched = computed(() => {
  const l = loc.value
  if (!l || !isViewShown('files') || !panelReady()) return null
  if (filesSupport(l.machine) === 'outdated') return null
  const m = l.machine
  const rootState = folderOf(m, l.root)
  if (rootState === undefined || rootState.status === 'loading') return null
  const paths = new Map([[pathKey(m, l.root), l.root]])
  for (const e of l.expanded) {
    if (folderOf(m, e)?.status === 'ready' && !paths.has(pathKey(m, e))) paths.set(pathKey(m, e), e)
  }
  return { m, paths: [...paths.values()], key: [m, ...paths.keys()].join('\u0001') }
})

let unwatch: (() => void) | null = null
watch(
  () => watched.value?.key ?? null,
  () => {
    unwatch?.()
    unwatch = null
    const w = watched.value
    if (w) unwatch = watchStat(w.m, w.paths, (c) => onWatch(w.m, c))
  },
  { immediate: true },
)
onBeforeUnmount(() => unwatch?.())

const lastStat = new Map<string, StatItem>()

function onWatch(m: MachineId, c: WatchChange) {
  if (c.type === 'online') readAll(m)
  if (c.type !== 'changed') return
  const key = pathKey(m, c.item.path)
  const before = lastStat.get(key)
  lastStat.set(key, c.item)
  void follow(m, c.item, before)
}

const outOfDate = (state: FolderState | undefined, item: StatItem) =>
  state?.status === 'ready' && (item.kind !== 'dir' || item.mtime !== state.mtime)

const NOT_THERE = new Set(['DIR_NOT_FOUND', 'NOT_A_DIR'])

async function follow(m: MachineId, item: StatItem, before: StatItem | undefined) {
  const state = folderOf(m, item.path)
  if (state?.status === 'error') {
    const appeared = item.kind === 'dir' && before?.kind !== 'dir'
    if (!state.retry && NOT_THERE.has(state.code) && appeared) void loadFolder(m, item.path)
    return
  }
  if (!outOfDate(state, item)) return
  await refreshFolder(m, item.path)
  const key = pathKey(m, item.path)
  if (lastStat.get(key) === item && outOfDate(folderOf(m, item.path), item)) {
    await refreshFolder(m, item.path)
  }
  forgetGone(m, item.path)
}

function readAll(m: MachineId) {
  const l = loc.value
  if (!l || l.machine !== m) return
  for (const path of [l.root, ...l.expanded]) {
    const state = folderOf(m, path)
    if (state?.status === 'ready') void refreshFolder(m, path).then(() => forgetGone(m, path))
    else if (state?.status === 'error') void loadFolder(m, path)
  }
}

function forgetGone(m: MachineId, path: string) {
  const l = loc.value
  const state = folderOf(m, path)
  if (!l || l.machine !== m || state?.status !== 'ready') return
  if (state.entries.length < state.total) return
  const key = pathKey(m, path)
  const there = new Set(
    state.entries
      .filter((e) => e.kind === 'dir')
      .map((e) => pathKey(m, joinPath(m, state.path, e.name))),
  )
  for (const e of l.expanded) {
    const parent = parentOf(m, e)
    if (parent === null || pathKey(m, parent) !== key || there.has(pathKey(m, e))) continue
    if (pane.location?.expanded.includes(e)) toggleExpanded(pane, e)
  }
}

watch(
  () => [machine.value, support.value === 'ok'] as const,
  ([m, ok], before) => {
    if (ok && before && before[0] === m && !before[1]) readAll(m)
  },
)

const transfersShown = computed(() => transfersView.open && !severalPanes.value)
const covered = computed(() => trashOpen(pane.id) || transfersView.open)
const isDrawn = computed(() => rightView.value === 'files' && paneShown(pane.id))

const notePlace = 'shrink-0 border-b border-line px-3 py-2 text-[12.5px]'
const smallBtn =
  'h-6 shrink-0 rounded-md border border-line px-2 text-[11.5px] font-medium text-fg hover:bg-sunken disabled:cursor-not-allowed disabled:text-faint'
</script>

<template>
  <div class="flex min-h-0 flex-1 flex-col" data-test="file-panel">
    <PanelBar @fail="typedError = $event" />
    <template v-if="!covered">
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
    </template>
    <div
      v-if="typedError ?? (covered ? null : rootError)"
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
    <p
      v-if="loc === null && !transfersShown"
      class="p-3 text-[13px] text-muted"
      data-test="tree-loading"
    >
      {{ texts.loading }}
    </p>
    <FileTree
      v-else-if="loc !== null"
      v-show="!covered"
      :rows="rows"
      :machine="machine"
      :stale="stale && hasTree"
      :shown="!covered && isDrawn"
    />
    <TrashView
      v-if="trashOpen(pane.id) && loc !== null"
      :machine="machine"
      :shown="!transfersView.open && isDrawn"
    />
    <TransfersView v-if="transfersShown" />
    <PanelFooter scope="pane" />
    <UpdateConfirm v-if="asking" :plan="asking" @close="asking = null" />
  </div>
</template>
