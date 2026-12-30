<script setup lang="ts">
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
const blocked = computed(() => {
  if (manage.value === 'ok') return null
  return manage.value === 'offline'
    ? texts.filesOffline(name.value)
    : texts.filesManageOutdated(name.value, view.value?.remoteVersion ?? texts.versionUnknown)
})

const status = ref<'loading' | 'ready' | 'error'>('loading')
const items = ref<TrashItem[]>([])
const errorMessage = ref<string | null>(null)

// `clientHeight` itself is not reactive. jsdom has no layout: there the window's height.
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

// Hidden, the list has no layout: its `scrollTop` cannot be set and reads 0.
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

const busy = reactive(new Set<string>())
const emptying = ref(false)
const actionError = ref<string | null>(null)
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
