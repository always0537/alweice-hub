<script setup lang="ts">
// The files panel's top (PRD-37 C5), in three rows: which machine; up one level and the root's path
// to type over; Places and what is done in the root. Below them the drives of a machine with more
// than one. The main list's also has its pin and, on a wide screen, New panel and the transfers
// between machines (PaneTabs has those two on a narrow one); one added has its Close. A typed path that is a file opens it and makes its folder
// the root (decision 33); one that cannot be opened says why (`fail`) and leaves the panel where it
// was.
import { computed, ref, useId, watch } from 'vue'
import { ApiError, Unreachable } from '../../api'
import { listDir, statPaths } from '../../files/api'
import { closePane, focusDrawn, paneElement } from '../../files/extraPanes'
import { goUp, MAIN, panes, reveal, setMachine, setRoot, usePane } from '../../files/panes'
import { parentOf } from '../../files/path'
import { pinMain, pinned, unpinMain } from '../../files/pin'
import { recordRoot } from '../../files/roots'
import { closeTransfers } from '../../files/transfersView'
import { folderOf } from '../../files/tree'
import { machinesState, machineOf } from '../../machines'
import { texts } from '../../texts'
import { narrowScreen } from '../../workspace/layout'
import { openFile } from '../../workspace/tabs'
import Icon from '../ui/Icon.vue'
import Select, { type SelectOption } from '../ui/Select.vue'
import { iconButton, iconDivider } from './iconButton'
import NewPanelButton from './NewPanelButton.vue'
import PlacesMenu from './PlacesMenu.vue'
import TopActions from './TopActions.vue'
import TransfersButton from './TransfersButton.vue'

const emit = defineEmits<{ fail: [message: string | null] }>()

const pane = usePane()
const loc = computed(() => pane.location)
const machine = computed(() => loc.value?.machine ?? 'local')

const options = computed<SelectOption[]>(() =>
  machinesState.order.flatMap((id): SelectOption[] => {
    if (id === 'local') return [{ id, label: texts.localMachine }]
    const view = machineOf(id)
    if (!view) return []
    return [
      {
        id,
        label: view.name,
        description: texts.machineState[view.state],
        disabled: view.state !== 'connected',
      },
    ]
  }),
)

// Every move the user makes here closes the transfers list: what moves is the tree it hides.
const picked = computed({
  get: () => machine.value,
  set: (id: string) => {
    if (id !== machine.value || !loc.value) {
      closeTransfers()
      setMachine(pane, id)
    }
  },
})

function goUpTo(parent: string) {
  closeTransfers()
  goUp(pane, parent)
}

function pickDrive(r: string) {
  closeTransfers()
  setRoot(pane, r, false)
}

/** The root as read: its folder, or an error reading it. */
const root = computed(() => {
  const l = loc.value
  return l ? folderOf(l.machine, l.root) : undefined
})

/** One level up from the root: as the machine says, or worked out when the root cannot be read. */
const up = computed(() => {
  const l = loc.value
  const r = root.value
  if (!l || !r) return null
  if (r.status === 'ready') return r.parent
  if (r.status === 'error') return parentOf(l.machine, l.root)
  return null
})

const drives = computed(() =>
  root.value?.status === 'ready' && root.value.roots.length > 1 ? root.value.roots : [],
)

const typed = ref(loc.value?.root ?? '')
// Moved, the field shows the new root. The root read as the machine spells it (`~` becoming the
// home folder) is no move: it replaces only the root shown, not what is being typed.
let shownAt = pane.moves
watch(
  () => loc.value && `${loc.value.machine}\u0000${loc.value.root}`,
  (_, before) => {
    const moved = pane.moves !== shownAt
    shownAt = pane.moves
    const was = before?.split('\u0000')[1]
    if (moved || typed.value === was) typed.value = loc.value?.root ?? ''
  },
)

// Each Enter takes a number: an answer for an earlier one, or one after the panel moved meanwhile
// (to another folder, machine or conversation), is dropped.
let generation = 0

async function go() {
  const text = typed.value.trim()
  const l = loc.value
  if (!text || !l) return
  const m = l.machine
  const mine = ++generation
  const moves = pane.moves
  const stale = () => mine !== generation || pane.moves !== moves
  try {
    const [item] = await statPaths(m, [text])
    if (stale() || !item) return
    if (item.kind === 'dir') {
      emit('fail', null)
      closeTransfers()
      setRoot(pane, item.path)
      void recordRoot(m, item.path)
      return
    }
    if (item.kind === 'file') {
      emit('fail', null)
      closeTransfers()
      const folder = parentOf(m, item.path) ?? item.path
      setRoot(pane, folder)
      void recordRoot(m, folder)
      reveal(m, item.path, pane.id)
      openFile(m, item.path)
      return
    }
    // Not there when asked, or not a full path: the folder's own answer says which.
    const page = await listDir(m, text, 0)
    if (stale()) return
    emit('fail', null)
    closeTransfers()
    setRoot(pane, page.path)
    void recordRoot(m, page.path)
  } catch (e) {
    if (stale()) return
    // Can't reach the core: the app says so.
    if (e instanceof ApiError) emit('fail', e.message)
    else if (!(e instanceof Unreachable)) console.error(e)
  }
}

const pinLabel = computed(() => (pinned.value ? texts.unpinPanel : texts.pinPanel))

/** Closes this list; the focus goes to the one right of it, else left, else New panel. */
function closeList() {
  const at = panes.extra.findIndex((p) => p.id === pane.id)
  closePane(pane.id)
  const next = panes.extra[at] ?? panes.extra[at - 1]
  void focusDrawn(() =>
    next
      ? (paneElement(next.id)?.querySelector<HTMLElement>('[data-test=panel-close]') ?? null)
      : document.querySelector<HTMLElement>('[data-test=panel-new]'),
  )
}

const uid = useId()
const machineId = `panel-machine-${uid}`
const pathId = `panel-path-${uid}`
</script>

<template>
  <div class="flex shrink-0 flex-col gap-1.5 border-b border-line p-2" data-test="panel-top">
    <div class="flex min-w-0 flex-wrap items-center gap-0.5" data-test="panel-top-row">
      <span :id="`${machineId}-label`" class="sr-only">{{ texts.panelMachine }}</span>
      <div class="mr-0.5 min-w-24 flex-1" data-test="panel-machine">
        <Select
          :id="machineId"
          v-model="picked"
          :labelledby="`${machineId}-label`"
          icon="server"
          :options="options"
        />
      </div>
      <!-- `aria-disabled`, not `disabled`: unpinned, the list may wait for its place, and a button
      disabled then would lose the focus. -->
      <button
        v-if="pane.id === MAIN"
        type="button"
        :class="iconButton(pinned ? 'on' : 'plain')"
        :aria-disabled="loc === null || undefined"
        :aria-label="pinLabel"
        :data-tip="pinLabel"
        :data-pinned="pinned || undefined"
        data-test="panel-pin"
        @click="pinned ? unpinMain() : pinMain()"
      >
        <Icon name="pin" />
      </button>
      <NewPanelButton v-if="pane.id === MAIN && !narrowScreen" />
      <button
        v-if="pane.id !== MAIN"
        type="button"
        :class="iconButton()"
        :aria-label="texts.closePanel"
        :data-tip="texts.closePanel"
        data-test="panel-close"
        @click="closeList"
      >
        <Icon name="close" />
      </button>
    </div>
    <div class="flex min-w-0 items-center gap-0.5" data-test="panel-top-row">
      <button
        type="button"
        :class="iconButton()"
        :disabled="up === null"
        :aria-label="texts.upOneLevel"
        :data-tip="texts.upOneLevel"
        data-test="panel-up"
        @click="up !== null && goUpTo(up)"
      >
        <Icon name="arrowUp" />
      </button>
      <label class="sr-only" :for="pathId">{{ texts.folderCurrent }}</label>
      <input
        :id="pathId"
        v-model="typed"
        class="h-8 min-w-0 flex-1 rounded-lg border border-line bg-bg px-2.5 font-mono text-[12.5px] text-fg focus:border-accent focus:outline-none"
        spellcheck="false"
        enterkeyhint="go"
        data-test="panel-path"
        @keydown.enter.prevent="go"
      />
    </div>
    <div class="flex min-w-0 flex-wrap items-center gap-0.5" data-test="panel-top-row">
      <PlacesMenu :machine="machine" />
      <span :class="iconDivider" aria-hidden="true" />
      <TopActions :machine="machine" />
      <TransfersButton v-if="pane.id === MAIN && !narrowScreen" class="ml-auto" />
    </div>
    <div v-if="drives.length > 0" class="flex flex-wrap gap-1.5" role="group" :aria-label="texts.folderDrives">
      <button
        v-for="r in drives"
        :key="r"
        type="button"
        class="rounded-md border border-line px-2 py-0.5 font-mono text-xs text-muted hover:text-fg"
        data-test="panel-drive"
        @click="pickDrive(r)"
      >
        {{ r }}
      </button>
    </div>
  </div>
</template>
