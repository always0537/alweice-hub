<script setup lang="ts">
// Places (PRD-37 decisions 31, 47): a list that drops down from its button, with the machine's
// home folder first and below it two groups, the folders made root on purpose (PRD-43) and those
// its agents used last, read again on every opening. A group with nothing in it is left out.
// Picking one makes it the panel's root, every folder closed. Last comes Recently deleted (PRD-38
// C8), there also while the folders load; it cannot open on a machine whose files cannot be
// changed now.
import { computed, ref, useId, useTemplateRef } from 'vue'
import { listRecentFolders, type MachineId, type RecentFolder } from '../../api'
import { statPaths } from '../../files/api'
import { filesManage } from '../../files/manage'
import { setRoot, usePane } from '../../files/panes'
import { baseName, parentOf } from '../../files/path'
import { mergePlaces } from '../../files/places'
import { listRoots } from '../../files/roots'
import { closeTransfers } from '../../files/transfersView'
import { closeTrash, openTrash } from '../../files/trashView'
import { machineOf } from '../../machines'
import { sessionsOf } from '../../sessions'
import { texts } from '../../texts'
import { useAnchoredPopover } from '../ui/anchoredPopover'
import Icon from '../ui/Icon.vue'

const { machine } = defineProps<{ machine: MachineId }>()
const pane = usePane()

const uid = useId()
const panelId = `places-${uid}`
const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const panelEl = useTemplateRef<HTMLDivElement>('panel')

/** Below the button, its left edge under the button's, inside the window. */
function placeFor(r: DOMRect): Record<string, string> {
  const width = Math.min(300, window.innerWidth - 16)
  const left = Math.max(8, Math.min(r.left, window.innerWidth - 8 - width))
  return {
    left: `${left}px`,
    top: `${r.bottom + 4}px`,
    width: `${width}px`,
    maxHeight: `${Math.max(120, window.innerHeight - r.bottom - 12)}px`,
  }
}

const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(
  buttonEl,
  panelEl,
  placeFor,
)
const onKey = (e: KeyboardEvent) => void onEscape(e)

const loading = ref(false)
const home = ref<string | null>(null)
const roots = ref<string[]>([])
const recent = ref<RecentFolder[]>([])
const groups = computed(() =>
  [
    { id: 'root', title: texts.yourFolders, paths: roots.value },
    { id: 'recent', title: texts.agentFolders, paths: recent.value.map((f) => f.path) },
  ].filter((g) => g.paths.length > 0),
)
let generation = 0

async function read() {
  const mine = ++generation
  const m = machine
  loading.value = true
  home.value = null
  roots.value = []
  recent.value = []
  const homePath = statPaths(m, ['~'], { quiet: true }).then(
    (items) => (items[0] && items[0].kind !== 'missing' ? items[0].path : null),
    () => null,
  )
  const agents = sessionsOf(m).agents ?? []
  const lists = Promise.all(agents.map((a) => listRecentFolders(a.id, m).catch(() => [])))
  const [h, made, all] = await Promise.all([homePath, listRoots(m), lists])
  if (mine !== generation) return
  home.value = h
  roots.value = made
  recent.value = mergePlaces(m, h, all)
  loading.value = false
}

function toggle() {
  if (open.value) {
    hide(true)
    return
  }
  void read()
  void show()
}

function pick(path: string) {
  hide(true)
  closeTrash(pane.id)
  closeTransfers()
  setRoot(pane, path, false)
}

/** Why Recently deleted cannot open; `null` when it can. */
const trashBlocked = computed(() => {
  const state = filesManage(machine)
  if (state === 'ok') return null
  const view = machineOf(machine)
  const name = view?.name ?? machine
  return state === 'offline'
    ? texts.filesOffline(name)
    : texts.filesManageOutdated(name, view?.remoteVersion ?? texts.versionUnknown)
})

function pickTrash() {
  if (trashBlocked.value !== null) return
  hide(true)
  // Here rather than in `openTrash`: trashView.ts and transfersView.ts would import each other.
  closeTransfers()
  openTrash(pane.id)
}

const item =
  'flex w-full min-w-0 items-start gap-2 rounded-md px-2 py-1.5 text-left hover:bg-surface-hover focus-visible:bg-surface-hover focus-visible:outline-none'
</script>

<template>
  <button
    ref="button"
    type="button"
    class="inline-flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2 text-[13px] text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg"
    :class="open ? 'bg-sunken text-fg' : ''"
    :aria-expanded="open"
    :aria-controls="panelId"
    data-test="panel-places"
    @click="toggle"
    @keydown="onKey"
  >
    <Icon name="home" :size="14" />
    {{ texts.places }}
  </button>
  <div
    :id="panelId"
    ref="panel"
    popover="manual"
    role="list"
    tabindex="-1"
    :aria-label="texts.places"
    class="scroll-thin fixed inset-auto m-0 hidden flex-col overflow-y-auto rounded-lg border border-line bg-surface p-1 text-[13px] text-fg shadow-md outline-none open:flex"
    :style="place"
    data-test="places-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <div role="listitem">
      <button
        type="button"
        :class="item"
        :data-tip="home ?? undefined"
        data-test="place-home"
        @click="pick(home ?? '~')"
      >
        <Icon name="home" :size="14" class="mt-0.5 shrink-0 text-muted" />
        <span class="min-w-0 flex-1">
          <span class="block truncate">{{ texts.home }}</span>
          <span v-if="home" class="block truncate font-mono text-xs text-muted">{{ home }}</span>
        </span>
      </button>
    </div>
    <p v-if="loading" class="px-2 py-1.5 text-muted" data-test="places-loading">
      {{ texts.loading }}
    </p>
    <template v-else>
      <div v-for="g in groups" :key="g.id" role="listitem">
        <p
          :id="`places-${g.id}-${uid}`"
          class="px-2 pt-2 pb-1 text-xs font-medium text-muted"
          data-test="places-title"
        >
          {{ g.title }}
        </p>
        <div role="list" :aria-labelledby="`places-${g.id}-${uid}`">
          <div v-for="path in g.paths" :key="path" role="listitem">
            <button
              type="button"
              :class="item"
              :data-tip="path"
              :data-test="`place-${g.id}`"
              @click="pick(path)"
            >
              <Icon name="folder" :size="14" class="mt-0.5 shrink-0 text-muted" />
              <span class="min-w-0 flex-1">
                <span class="block truncate" data-test="place-name">{{ baseName(machine, path) }}</span>
                <span class="block truncate font-mono text-xs text-muted" data-test="place-parent">{{
                  parentOf(machine, path) ?? ''
                }}</span>
              </span>
            </button>
          </div>
        </div>
      </div>
    </template>
    <div role="listitem" class="mt-1 border-t border-line pt-1">
      <button
        type="button"
        :class="[item, 'aria-disabled:cursor-not-allowed aria-disabled:opacity-45']"
        :aria-disabled="trashBlocked !== null || undefined"
        :data-tip="trashBlocked ?? undefined"
        data-test="place-trash"
        @click="pickTrash"
      >
        <Icon name="trash" :size="14" class="mt-0.5 shrink-0 text-muted" />
        <span class="min-w-0 flex-1 truncate">{{ texts.recentlyDeleted }}</span>
      </button>
    </div>
  </div>
</template>
