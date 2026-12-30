<script setup lang="ts">
// The transfers between machines (PRD-39 C6), every machine's, in the files panel in place of its
// tree, or of all its file lists: the same list on every device, newest first, kept up by the core's events. Rows of one
// fixed height, four lines each whatever the state, only those in view drawn: progress coming in
// every second never moves the list, and a transfer added on top while the user is scrolled down
// leaves the first row in view where it is on screen.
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
import { ApiError, Unreachable } from '../../api'
import {
  cancelTransfer,
  clearFinished,
  isUnfinished,
  nameOf,
  reloadTransfers,
  type Transfer,
  transfers,
  transfersStatus,
} from '../../files/transfers'
import { frontPane, paneElement } from '../../files/extraPanes'
import { closeTransfers, focusBeforeTransfers, takesFocus } from '../../files/transfersView'
import { trashOpen } from '../../files/trashView'
import { texts } from '../../texts'
import Icon from '../ui/Icon.vue'
import { iconButton } from './iconButton'
import TransferDetails from './TransferDetails.vue'

const ROW_HEIGHT = 84
const OVERSCAN = 10

const titleId = `transfers-${useId()}`
const rootEl = useTemplateRef<HTMLElement>('root')
const backEl = useTemplateRef<HTMLButtonElement>('backButton')
const listEl = useTemplateRef<HTMLDivElement>('list')

const list = transfers()
const status = transfersStatus()

// The first row, or Back to files when there is none.
onMounted(async () => {
  if (!takesFocus()) return
  await nextTick()
  const row = rootEl.value?.querySelector<HTMLElement>('[data-test=transfer-row]')
  ;(row ?? backEl.value)?.focus()
})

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

function onScroll() {
  scrollTop.value = listEl.value?.scrollTop ?? 0
}

const drawn = computed(() => {
  const first = Math.max(0, Math.floor(scrollTop.value / ROW_HEIGHT) - OVERSCAN)
  const last = Math.min(
    list.value.length,
    Math.ceil((scrollTop.value + height.value) / ROW_HEIGHT) + OVERSCAN,
  )
  const out: { t: Transfer; i: number }[] = []
  for (let i = first; i < last; i++) out.push({ t: list.value[i]!, i })
  return out
})

// Before the new rows are drawn (`pre`), the first row fully in view and how far it is from the
// top; once drawn, scrolled so it is there again. At the very top nothing is kept: a new transfer
// shows there.
watch(
  list,
  async (now, before) => {
    const el = listEl.value
    const top = el?.scrollTop ?? 0
    if (!el || top === 0) return
    const at = Math.ceil(top / ROW_HEIGHT)
    const anchor = before[at]
    if (!anchor) return
    const offset = at * ROW_HEIGHT - top
    const moved = now.findIndex((t) => t.id === anchor.id)
    if (moved < 0 || moved === at) return
    // The list's new height first: a scroll position past the old end would be cut short.
    await nextTick()
    el.scrollTop = Math.max(0, moved * ROW_HEIGHT - offset)
    scrollTop.value = el.scrollTop
  },
  { flush: 'pre' },
)

const anyFinished = computed(() => list.value.some((t) => !isUnfinished(t)))

function progressOf(t: Transfer): string {
  if (t.state !== 'running' && t.state !== 'waiting') return ''
  const pct = t.bytes > 0 ? Math.floor((t.doneBytes * 100) / t.bytes) : 0
  // Waiting, nothing moves: what it last went at says nothing about now.
  const running = t.state === 'running'
  const speed = running && t.speed !== null ? texts.fileSize(t.speed) : texts.notKnown
  const eta = running && t.eta !== null ? texts.elapsed(t.eta * 1000) : texts.notKnown
  const done = texts.fileSize(t.doneBytes)
  return texts.transferProgress(done, texts.fileSize(t.bytes), pct, speed, eta)
}

function waitOf(t: Transfer): string {
  const w = t.wait
  if (!w) return ''
  const m = nameOf(w.machine)
  if (w.why === 'incompatible') return texts.transferWaitNeeds(m, w.need ?? texts.versionUnknown)
  if (w.why === 'updating') return texts.transferWaitUpdating(m)
  return texts.transferWaitOffline(m)
}

function stateOf(t: Transfer): string {
  switch (t.state) {
    case 'queued':
      return texts.transferQueued
    case 'running':
      return ''
    case 'waiting':
      return waitOf(t)
    case 'done':
      return texts.transferDone
    case 'partial':
      return texts.transferPartly(t.failed)
    case 'failed':
      return texts.transferFailed
    case 'cancelled':
      return texts.cancelled
  }
}

const nameOn = (action: string, t: Transfer) =>
  texts.actionOn(action, texts.transferName(t.name, t.count))

const hasDetails = (t: Transfer) => t.state === 'partial' || t.state === 'failed'
/** The transfer whose Details are open. */
const details = ref<Transfer | null>(null)

/** The transfers being cancelled: their Cancel is off meanwhile. */
const cancelling = reactive(new Set<string>())
const clearing = ref(false)
/** Why cancelling or clearing failed; gone with the next one. */
const actionError = ref<string | null>(null)

async function act(run: () => Promise<void>) {
  actionError.value = null
  try {
    await run()
  } catch (e) {
    // Not reached, the app as a whole says so.
    if (e instanceof ApiError) actionError.value = e.message
    else if (!(e instanceof Unreachable)) throw e
  }
}

async function cancel(t: Transfer) {
  cancelling.add(t.id)
  try {
    await act(() => cancelTransfer(t.id))
  } finally {
    cancelling.delete(t.id)
  }
}

async function clear() {
  clearing.value = true
  try {
    await act(clearFinished)
  } finally {
    clearing.value = false
  }
}

/**
 * Back to the lists, the focus where it was before; else on the main one's own row (the one
 * shown's, on a narrow screen), or on the Transfers button when its tree has none to show. The
 * lists stay scrolled as they were.
 */
async function back() {
  closeTransfers()
  await nextTick()
  const front = frontPane()
  const row = trashOpen(front)
    ? null
    : paneElement(front)?.querySelector<HTMLElement>(
        '[data-test=tree] [data-test=tree-item][tabindex="0"]',
      )
  const to =
    focusBeforeTransfers() ??
    row ??
    document.querySelector<HTMLElement>('[data-test=transfers-button]')
  to?.focus({ preventScroll: true })
}

const smallBtn =
  'h-6 shrink-0 rounded-md border border-line px-2 text-[11.5px] font-medium text-fg enabled:hover:bg-sunken disabled:cursor-not-allowed disabled:text-faint'
const line = 'h-4 min-w-0 truncate text-xs leading-4 text-muted'
</script>

<template>
  <section
    ref="root"
    class="flex min-h-0 flex-1 flex-col"
    :aria-labelledby="titleId"
    data-test="transfers"
  >
    <div class="flex shrink-0 items-center gap-1.5 border-b border-line px-2 py-1.5">
      <button
        ref="backButton"
        type="button"
        :class="iconButton()"
        :aria-label="texts.backToFiles"
        :data-tip="texts.backToFiles"
        data-test="transfers-back"
        @click="back"
      >
        <Icon name="chevron" class="rotate-180" />
      </button>
      <h2
        :id="titleId"
        class="min-w-0 flex-1 truncate text-[13px] font-semibold"
        data-test="transfers-title"
      >
        {{ texts.transfersTitle }}
      </h2>
      <button
        type="button"
        :class="iconButton()"
        :disabled="!anyFinished || clearing"
        :aria-label="texts.clearFinished"
        :data-tip="texts.clearFinished"
        data-test="transfers-clear"
        @click="clear"
      >
        <Icon name="listCheck" />
      </button>
    </div>
    <p
      v-if="actionError"
      role="alert"
      class="shrink-0 border-b border-line px-3 py-2 text-[12.5px] text-error"
      data-test="transfers-action-error"
    >
      {{ actionError }}
    </p>
    <p
      v-if="status === 'loading'"
      class="p-3 text-[13px] text-muted"
      data-test="transfers-loading"
    >
      {{ texts.loading }}
    </p>
    <div
      v-else-if="status === 'error'"
      role="alert"
      class="flex flex-wrap items-center gap-1.5 p-3 text-[13px] text-error"
      data-test="transfers-error"
    >
      <span>{{ texts.transfersUnreadable }}</span>
      <button type="button" :class="smallBtn" data-test="transfers-retry" @click="reloadTransfers">
        {{ texts.retry }}
      </button>
    </div>
    <p
      v-else-if="list.length === 0"
      class="p-3 text-[13px] text-muted"
      data-test="transfers-empty"
    >
      {{ texts.noTransfers }}
    </p>
    <div
      v-else
      ref="list"
      role="list"
      :aria-labelledby="titleId"
      class="scroll-thin min-h-0 flex-1 overflow-y-auto [overflow-anchor:none]"
      data-test="transfers-list"
      @scroll="onScroll"
    >
      <div class="relative" :style="{ height: `${list.length * ROW_HEIGHT}px` }">
        <div
          v-for="{ t, i } in drawn"
          :key="t.id"
          role="listitem"
          tabindex="-1"
          class="absolute inset-x-0 flex items-center gap-2 border-b border-line px-3 outline-none focus-visible:bg-sunken"
          :style="{ top: `${i * ROW_HEIGHT}px`, height: `${ROW_HEIGHT}px` }"
          :data-id="t.id"
          data-test="transfer-row"
        >
          <div class="flex min-w-0 flex-1 flex-col gap-0.5">
            <div
              class="h-[18px] min-w-0 truncate text-[13px] leading-[18px]"
              data-test="transfer-name"
            >
              {{ texts.transferName(t.name, t.count) }}
            </div>
            <div :class="line" data-test="transfer-direction">
              {{ texts.transferDirection(nameOf(t.from), nameOf(t.to)) }}
            </div>
            <div :class="line" data-test="transfer-state">{{ stateOf(t) }}</div>
            <div :class="[line, 'tabular-nums']" data-test="transfer-progress">
              {{ progressOf(t) }}
            </div>
          </div>
          <button
            v-if="isUnfinished(t)"
            type="button"
            :class="iconButton()"
            :disabled="cancelling.has(t.id)"
            :aria-label="nameOn(texts.cancel, t)"
            :data-tip="texts.cancel"
            data-test="transfer-cancel"
            @click="cancel(t)"
          >
            <Icon name="close" />
          </button>
          <button
            v-else-if="hasDetails(t)"
            type="button"
            :class="iconButton()"
            :aria-label="nameOn(texts.details, t)"
            :data-tip="texts.details"
            data-test="transfer-details"
            @click="details = t"
          >
            <Icon name="info" />
          </button>
        </div>
      </div>
    </div>
    <TransferDetails v-if="details" :transfer="details" @close="details = null" />
  </section>
</template>
