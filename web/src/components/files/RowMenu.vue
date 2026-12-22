<script setup lang="ts">
// The menu of the tree's rows (PRD-38 C6a): opened by a row's "⋯" button, below it, or by a right
// click, where the pointer is. One menu for the whole tree; what it lists is what is registered
// (`treeActions`) and offered on the rows it is for. A protected item, or a machine whose Hub
// cannot change files or take part in a transfer, says why the changing items are missing.
import { computed, nextTick, shallowRef, useId, useTemplateRef } from 'vue'
import type { MachineId } from '../../api'
import { clipboard } from '../../files/clipboard'
import { filesManage } from '../../files/manage'
import { usePane } from '../../files/panes'
import { filesTransfer } from '../../files/transfers'
import {
  contextOf,
  menuActionsFor,
  runAction,
  type EntryRow,
  type RowAction,
} from '../../files/treeActions'
import { machineOf } from '../../machines'
import { texts } from '../../texts'
import { useAnchoredPopover } from '../ui/anchoredPopover'

const { machine } = defineProps<{ machine: MachineId }>()
const pane = usePane()
const emit = defineEmits<{
  /** The menu closed; `refocus`: give the focus back to its row. */
  closed: [refocus: boolean]
}>()

const panelId = `row-menu-${useId()}`
// The row's element: a press on it does not count as outside, and the menu closes once the tree
// it is in scrolls.
const anchor = shallowRef<HTMLElement | null>(null)
const panelEl = useTemplateRef<HTMLDivElement>('panel')
const target = shallowRef<{ row: EntryRow; rows: EntryRow[] } | null>(null)
/** Where it opens: a point (right click), or below this box (the "⋯" button). */
let from: { x: number; y: number } | DOMRect | null = null

const WIDTH = 200

function placeFor(r: DOMRect): Record<string, string> {
  const width = Math.min(WIDTH, window.innerWidth - 16)
  const at = from ?? r
  const x = at instanceof DOMRect ? at.right - width : at.x
  const y = at instanceof DOMRect ? at.bottom + 4 : at.y
  const left = Math.max(8, Math.min(x, window.innerWidth - 8 - width))
  // Too near the bottom: above the point, or above the button.
  const room = window.innerHeight - y - 8
  const above = room < 160
  const top = above ? Math.max(8, (at instanceof DOMRect ? at.top - 4 : y) - 240) : y
  return {
    left: `${left}px`,
    top: `${top}px`,
    width: `${width}px`,
    maxHeight: `${Math.max(120, above ? 240 : room)}px`,
  }
}

const firstItem = () => panelEl.value?.querySelector<HTMLElement>('[role=menuitem]')
const { open, place, show, hide, onFocusOut } = useAnchoredPopover(
  anchor,
  panelEl,
  placeFor,
  firstItem,
)

const ctx = computed(() => contextOf(machine, 'menu', pane.id))
const items = computed(() => (target.value ? menuActionsFor(target.value.rows, ctx.value) : []))

/** Why changing items are missing: the item's protection, then the machine's Hub. */
const notes = computed(() => {
  const t = target.value
  if (!t) return []
  const out: string[] = []
  if (t.rows.length === 1) {
    const lock = t.row.lock
    if (lock === 'hub') out.push(texts.lockHub)
    else if (lock === 'trash') out.push(texts.lockTrash)
    else if (lock === 'root') out.push(texts.lockRoot)
  }
  if (filesManage(machine) === 'outdated') {
    const view = machineOf(machine)
    out.push(
      texts.filesManageOutdated(
        view?.name ?? machine,
        view?.remoteVersion ?? texts.versionUnknown,
      ),
    )
  }
  out.push(...transferNotes(t))
  return out
})

/**
 * Why Paste is missing on a folder while what was cut or copied is another machine's: one of the
 * two runs a Hub without transfers. Not when either is offline, which says so elsewhere.
 */
function transferNotes(t: { row: EntryRow; rows: EntryRow[] }): string[] {
  const from = clipboard.value?.machine
  if (t.rows.length !== 1 || !t.row.dir || from === undefined || from === machine) return []
  if (!ctx.value.canPutInto(t.row)) return []
  if (filesManage(from) !== 'ok' || filesManage(machine) !== 'ok') return []
  return [from, machine]
    .filter((m) => filesTransfer(m) === 'outdated')
    .map((m) => {
      const view = machineOf(m)
      return texts.transferOutdated(view?.name ?? m, view?.remoteVersion ?? texts.versionUnknown)
    })
}

/**
 * Opens the menu for `rows` (`row`'s, or the selection it is in), from row element `el`: below
 * `button`, or at `point`.
 */
async function openFor(
  row: EntryRow,
  rows: EntryRow[],
  el: HTMLElement,
  at: { x: number; y: number } | HTMLElement,
) {
  if (open.value) hide(false)
  target.value = { row, rows }
  anchor.value = el
  from = at instanceof HTMLElement ? at.getBoundingClientRect() : at
  await nextTick()
  await show()
}

function close(refocus: boolean) {
  if (!open.value) return
  hide(false)
  emit('closed', refocus)
}

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape' || e.key === 'Tab') {
    if (e.key === 'Escape') {
      e.preventDefault()
      e.stopPropagation()
    }
    close(e.key === 'Escape')
    return
  }
  if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Home' && e.key !== 'End') return
  e.preventDefault()
  const all = [...(panelEl.value?.querySelectorAll<HTMLElement>('[role=menuitem]') ?? [])]
  if (all.length === 0) return
  const at = all.indexOf(document.activeElement as HTMLElement)
  const to =
    e.key === 'Home'
      ? 0
      : e.key === 'End'
        ? all.length - 1
        : (at + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length
  all[to]!.focus()
}

const hrefOf = (a: RowAction) => (target.value ? a.href?.(target.value.rows, ctx.value) : undefined)

function pick(a: RowAction) {
  const t = target.value
  if (!t) return
  close(true)
  if (hrefOf(a) !== undefined) return
  void runAction(a, t.rows, ctx.value)
}

const openKey = computed(() => (open.value ? (target.value?.row.key ?? null) : null))

defineExpose({ openFor, openKey, close })
</script>

<template>
  <div
    :id="panelId"
    ref="panel"
    popover="manual"
    role="menu"
    tabindex="-1"
    :aria-label="texts.moreActions"
    class="scroll-thin fixed inset-auto m-0 hidden flex-col overflow-y-auto rounded-lg border border-line bg-surface py-1 text-[13px] text-fg shadow-md outline-none open:flex"
    :style="place"
    :data-open="open"
    data-test="row-menu"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <p
      v-for="note in notes"
      :key="note"
      class="px-3 py-1.5 text-[12px] text-muted"
      data-test="row-menu-note"
    >
      {{ note }}
    </p>
    <template v-for="a in items" :key="a.id">
      <a
        v-if="hrefOf(a) !== undefined"
        role="menuitem"
        tabindex="-1"
        class="mx-1 rounded-md px-2 py-1.5 text-left hover:bg-surface-hover focus:bg-surface-hover focus:outline-none"
        :href="hrefOf(a)"
        download
        :data-action="a.id"
        @click="pick(a)"
        >{{ a.label(target?.rows) }}</a
      >
      <button
        v-else
        type="button"
        role="menuitem"
        tabindex="-1"
        class="mx-1 rounded-md px-2 py-1.5 text-left hover:bg-surface-hover focus:bg-surface-hover focus:outline-none"
        :data-action="a.id"
        @click="pick(a)"
      >
        {{ a.label(target?.rows) }}
      </button>
    </template>
  </div>
</template>
