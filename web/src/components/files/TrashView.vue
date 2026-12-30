<script setup lang="ts">
// Recently deleted (PRD-38 C8): machine `machine`'s trash, in a file list in place of its
// tree, newest first as the core lists it. Rows of a fixed height, only those in view drawn, so a
// trash of thousands scrolls as one of ten. Read again whenever the machine says its trash
// changed (another window, another device); the first row fully in view then stays where it is on
// screen. Nothing in it can be pressed while the machine's files cannot be changed (offline, or a
// Hub too old to manage them).
//
// Restoring goes through `restoreAsking`, which asks about names taken and shows how it went at
// the bottom of the panel; deleting for good and emptying ask first. Each is read again after,
// without waiting for the machine's event.
import {
  computed,
  nextTick,
  onBeforeUnmount,
  onMounted,
  reactive,
  ref,
  useId,
  useTemplateRef,
  watch,
} from 'vue'
import { ApiError, type MachineId, Unreachable } from '../../api'
import {
  deleteForever,
  emptyTrash,
  filesManage,
  listTrash,
  onTrashChanged,
  restoreAsking,
  type TrashItem,
} from '../../files/manage'
import { usePane } from '../../files/panes'
import { parentOf } from '../../files/path'
import { closeTrash, focusBefore } from '../../files/trashView'
import { machineOf } from '../../machines'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import Modal from '../ui/Modal.vue'
import { iconButton } from './iconButton'

const { machine, shown } = defineProps<{
  machine: MachineId
  /** Whether the view shows; the panel hides its list (`v-show`) behind another one. */
  shown: boolean
}>()
const pane = usePane()

const ROW_HEIGHT = 52
const OVERSCAN = 10

const titleId = `trash-${useId()}`
const titleEl = useTemplateRef<HTMLHeadingElement>('title')
const listEl = useTemplateRef<HTMLDivElement>('list')
onMounted(() => titleEl.value?.focus())

const view = computed(() => (machine === 'local' ? null : machineOf(machine)))
const name = computed(() => view.value?.name ?? machine)
const manage = computed(() => filesManage(machine))
/** Why nothing can be pressed; `null` when it can. */
const blocked = computed(() => {
  if (manage.value === 'ok') return null
  return manage.value === 'offline'
    ? texts.filesOffline(name.value)
    : texts.filesManageOutdated(name.value, view.value?.remoteVersion ?? texts.versionUnknown)
})

const status = ref<'loading' | 'ready' | 'error'>('loading')
const items = ref<TrashItem[]>([])
/** The core's own reason the trash could not be read; `null` when it did not answer. */
const errorMessage = ref<string | null>(null)

// The list's height, measured again as it changes: `clientHeight` itself is not reactive. No
// layout (jsdom): the window's.
const scrollTop = ref(0)
const height = ref(window.innerHeight)
function measure() {
  height.value = listEl.value?.clientHeight || window.innerHeight
}
const resizes = new ResizeObserver(measure)
watch(listEl, (el, before) => {
  if (before) resizes.unobserve(before)
  scrollTop.value = el?.scrollTop ?? 0
  if (el) {
    resizes.observe(el)
    measure()
  }
})
window.addEventListener('resize', measure)
onBeforeUnmount(() => {
  resizes.disconnect()
  window.removeEventListener('resize', measure)
})

// Whether the list has a layout: hidden, its own `scrollTop` cannot be set and reads 0, so the one
// kept here is where it is to be. Behind `shown` by one update, as the panel draws after it.
let visible = shown

function scrollTo(top: number) {
  scrollTop.value = Math.max(0, top)
  const el = listEl.value
  if (!el || !visible) return
  el.scrollTop = scrollTop.value
  scrollTop.value = el.scrollTop
}
function onScroll() {
  if (visible) scrollTop.value = listEl.value?.scrollTop ?? 0
}
watch(
  () => shown,
  async (now) => {
    visible = false
    if (!now) return
    await nextTick()
    if (!shown) return
    visible = true
    scrollTo(scrollTop.value)
  },
  { flush: 'sync' },
)

const drawn = computed(() => {
  const first = Math.max(0, Math.floor(scrollTop.value / ROW_HEIGHT) - OVERSCAN)
  const last = Math.min(
    items.value.length,
    Math.ceil((scrollTop.value + height.value) / ROW_HEIGHT) + OVERSCAN,
  )
  const out: { item: TrashItem; i: number }[] = []
  for (let i = first; i < last; i++) out.push({ item: items.value[i]!, i })
  return out
})

/** Takes `list` in place of the rows, the first row fully in view kept where it is on screen. */
async function show(list: TrashItem[]) {
  const top = visible ? (listEl.value?.scrollTop ?? 0) : scrollTop.value
  const at = Math.ceil(top / ROW_HEIGHT)
  const anchor = status.value === 'ready' ? items.value[at] : undefined
  const offset = at * ROW_HEIGHT - top
  items.value = list
  status.value = 'ready'
  if (!anchor) return
  const moved = list.findIndex((t) => t.id === anchor.id)
  if (moved < 0 || moved === at) return
  // The list's new height first: a scroll position past the old end would be cut short.
  await nextTick()
  scrollTo(moved * ROW_HEIGHT - offset)
}

// Each reading takes a number: one that ends after a later one began is dropped.
let generation = 0

async function load() {
  const mine = ++generation
  try {
    const list = await listTrash(machine)
    if (mine === generation) await show(list)
  } catch (e) {
    if (mine !== generation) return
    if (e instanceof ApiError) errorMessage.value = e.message
    else if (e instanceof Unreachable) errorMessage.value = null
    else throw e
    status.value = 'error'
  }
}

function retry() {
  status.value = 'loading'
  void load()
}

// Read when it shows, also on a machine offline (it may show again so, the panel closed and
// opened meanwhile): its error then says so rather than loading for good. Read again once the
// machine's files can be changed again (they may have changed meanwhile); kept as read while
// they cannot.
void load()
watch(
  () => manage.value === 'ok',
  (ok, before) => {
    if (ok && before === false) void load()
  },
)

let unlisten: (() => void) | null = null
watch(
  () => machine,
  (m) => {
    unlisten?.()
    unlisten = onTrashChanged(m, () => void load())
  },
  { immediate: true },
)
onBeforeUnmount(() => unlisten?.())

const timeFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })
const whenOf = (t: TrashItem) =>
  (t.reason === 'replaced' ? texts.replacedAt : texts.deletedAt)(timeFormat.format(t.at))
const whereOf = (t: TrashItem) => parentOf(machine, t.original) ?? t.original
const sizeOf = (t: TrashItem) => (t.size === null ? texts.sizeUnknown : texts.fileSize(t.size))

/** The items being restored or deleted for good: their buttons are off meanwhile. */
const busy = reactive(new Set<string>())
const emptying = ref(false)
/** Why deleting for good or emptying failed; gone with the next one. */
const actionError = ref<string | null>(null)
/** What is asked about before it is done; the question is open while it is set. */
const asking = ref<{ kind: 'one'; item: TrashItem } | { kind: 'all'; n: number } | null>(null)

const rowOff = (t: TrashItem) => blocked.value !== null || emptying.value || busy.has(t.id)
const emptyOff = computed(
  () =>
    blocked.value !== null ||
    emptying.value ||
    status.value !== 'ready' ||
    items.value.length === 0,
)

async function restoreOne(t: TrashItem) {
  busy.add(t.id)
  try {
    await restoreAsking(machine, [t.id], () => t.name)
  } finally {
    busy.delete(t.id)
    void load()
  }
}

async function confirmed() {
  const ask = asking.value
  asking.value = null
  if (!ask) return
  actionError.value = null
  if (ask.kind === 'one') busy.add(ask.item.id)
  else emptying.value = true
  try {
    if (ask.kind === 'one') await deleteForever(machine, [ask.item.id])
    else await emptyTrash(machine)
  } catch (e) {
    // Not reached, the app as a whole says so.
    if (e instanceof ApiError) actionError.value = e.message
    else if (!(e instanceof Unreachable)) throw e
  } finally {
    if (ask.kind === 'one') busy.delete(ask.item.id)
    else emptying.value = false
    void load()
  }
}

const question = computed(() => {
  const ask = asking.value
  if (!ask) return ''
  return ask.kind === 'one' ? texts.deleteForeverAsk(ask.item.name) : texts.emptyTrashAsk(ask.n)
})

/** Back to the tree, the focus where it was before (or on the tree's own row). */
async function back() {
  const panel = titleEl.value?.closest('[data-test=file-panel]')
  closeTrash(pane.id)
  await nextTick()
  const to =
    focusBefore(pane.id) ??
    panel?.querySelector<HTMLElement>('[data-test=tree] [data-test=tree-item][tabindex="0"]')
  to?.focus()
}

const smallBtn =
  'h-6 shrink-0 rounded-md border border-line px-2 text-[11.5px] font-medium text-fg enabled:hover:bg-sunken disabled:cursor-not-allowed disabled:text-faint'
</script>

<template>
  <section class="flex min-h-0 flex-1 flex-col" :aria-labelledby="titleId" data-test="trash">
    <div class="flex shrink-0 items-center gap-1.5 border-b border-line px-2 py-1.5">
      <button
        type="button"
        :class="iconButton()"
        :aria-label="texts.backToFiles"
        :data-tip="texts.backToFiles"
        data-test="trash-back"
        @click="back"
      >
        <Icon name="chevron" class="rotate-180" />
      </button>
      <h2
        :id="titleId"
        ref="title"
        tabindex="-1"
        class="min-w-0 flex-1 truncate text-[13px] font-semibold outline-none"
        data-test="trash-title"
      >
        {{ texts.recentlyDeleted }}
      </h2>
      <button
        type="button"
        :class="iconButton('danger')"
        :disabled="emptyOff"
        :aria-label="texts.emptyTrash"
        :data-tip="texts.emptyTrash"
        data-test="trash-empty-all"
        @click="asking = { kind: 'all', n: items.length }"
      >
        <Icon name="trashX" />
      </button>
    </div>
    <p
      v-if="actionError"
      role="alert"
      class="shrink-0 border-b border-line px-3 py-2 text-[12.5px] text-error"
      data-test="trash-action-error"
    >
      {{ actionError }}
    </p>
    <p
      v-if="blocked"
      role="status"
      class="shrink-0 border-b border-line px-3 py-2 text-[12.5px] text-muted"
      data-test="trash-blocked"
    >
      {{ blocked }}
    </p>
    <p v-if="status === 'loading'" class="p-3 text-[13px] text-muted" data-test="trash-loading">
      {{ texts.loading }}
    </p>
    <div
      v-else-if="status === 'error'"
      role="alert"
      class="flex flex-col gap-1.5 p-3 text-[13px]"
      data-test="trash-error"
    >
      <div class="flex flex-wrap items-center gap-1.5 text-error">
        <span>{{ texts.trashUnreadable }}</span>
        <button
          type="button"
          :class="smallBtn"
          :disabled="blocked !== null"
          data-test="trash-retry"
          @click="retry"
        >
          {{ texts.retry }}
        </button>
      </div>
      <p v-if="errorMessage" class="text-muted" data-test="trash-error-message">
        {{ errorMessage }}
      </p>
    </div>
    <p
      v-else-if="items.length === 0"
      class="p-3 text-[13px] text-muted"
      data-test="trash-empty"
    >
      {{ texts.trashEmpty }}
    </p>
    <div
      v-else
      ref="list"
      role="list"
      :aria-labelledby="titleId"
      class="scroll-thin min-h-0 flex-1 overflow-y-auto [overflow-anchor:none]"
      data-test="trash-list"
      @scroll="onScroll"
    >
      <div class="relative" :style="{ height: `${items.length * ROW_HEIGHT}px` }">
        <div
          v-for="{ item, i } in drawn"
          :key="item.id"
          role="listitem"
          class="absolute inset-x-0 flex items-center gap-2 border-b border-line px-3"
          :style="{ top: `${i * ROW_HEIGHT}px`, height: `${ROW_HEIGHT}px` }"
          :data-id="item.id"
          data-test="trash-row"
        >
          <Icon
            :name="item.kind === 'dir' ? 'folder' : 'file'"
            :size="14"
            class="shrink-0 text-faint"
          />
          <div class="flex min-w-0 flex-1 flex-col gap-0.5">
            <div class="flex min-w-0 items-baseline gap-2 text-[13px]">
              <span class="min-w-0 truncate" data-test="trash-name">{{ item.name }}</span>
              <span class="shrink-0 text-xs text-muted" data-test="trash-size">{{
                sizeOf(item)
              }}</span>
            </div>
            <div class="flex min-w-0 gap-1 text-xs text-muted">
              <span class="shrink-0" data-test="trash-when">{{ whenOf(item) }}</span>
              <span class="shrink-0">·</span>
              <span class="min-w-0 truncate font-mono" :data-tip="item.original" data-test="trash-where">{{
                whereOf(item)
              }}</span>
            </div>
          </div>
          <button
            type="button"
            :class="iconButton()"
            :disabled="rowOff(item)"
            :aria-label="texts.actionOn(texts.restore, item.name)"
            :data-tip="texts.restore"
            data-test="trash-restore"
            @click="restoreOne(item)"
          >
            <Icon name="restore" />
          </button>
          <button
            type="button"
            class="-ml-1.5"
            :class="iconButton('danger')"
            :disabled="rowOff(item)"
            :aria-label="texts.actionOn(texts.deleteForever, item.name)"
            :data-tip="texts.deleteForever"
            data-test="trash-delete"
            @click="asking = { kind: 'one', item }"
          >
            <Icon name="trashX" />
          </button>
        </div>
      </div>
    </div>
    <Modal v-if="asking" :title="question" @close="asking = null">
      <div class="flex justify-end gap-2">
        <Btn data-test="trash-cancel" @click="asking = null">{{ texts.cancel }}</Btn>
        <Btn variant="primary" data-test="trash-confirm" @click="confirmed">{{
          asking.kind === 'one' ? texts.deleteForever : texts.emptyTrash
        }}</Btn>
      </div>
    </Modal>
  </section>
</template>
