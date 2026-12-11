<script setup lang="ts">
// The agents' quota above the sidebar's footer (PRD-17): one row for each agent with a
// conversation on Hub's list (not what the search shows), in the order `usageRows` gives; none
// at all while there is no row. A row is the agent's name, then its windows: those of a group
// with no label on one line, each labelled group on a line of its own that starts with the label.
// What a row looks like comes from the data only, never from the kind of agent. Each window is a
// ring, the percent used and the time to its reset, which counts down here; the moment of the
// reset on hover. Not read yet or not readable: a short word instead of the windows. Read before
// but failing now: the last numbers with faded rings, and why on hover. When any line does not
// fit, every window of the panel keeps only its name and ring, the percent and the countdown
// moving to the hover; each line has an unseen copy as it shows in full, which is measured to
// tell. It sits outside the list's scrolling and never moves the scroll or the focus.
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'
import type { AgentQuota, QuotaWindow } from '../../api'
import { sessionsState } from '../../sessions'
import { texts } from '../../texts'
import {
  formatClock,
  keepQuotasOf,
  reasonOf,
  usageRows,
  usageState,
  windowView,
  type WindowView,
} from '../../usage'
import UsageRing from '../ui/UsageRing.vue'

// The countdowns count from this, moved on every second.
const now = ref(Date.now())
const tick = setInterval(() => (now.value = Date.now()), 1000)
onBeforeUnmount(() => clearInterval(tick))

const rows = computed(() =>
  usageRows(sessionsState.sessions, sessionsState.agents, usageState.kinds),
)

// An agent with no conversation left: its numbers are forgotten, so they do not show again
// before the core reads them anew. Not while the list loads, when no agent has a row.
watch(
  () => (sessionsState.sessions === null ? null : rows.value.map((r) => r.agentId).join('\n')),
  (ids) => {
    if (ids !== null) keepQuotasOf(rows.value.map((r) => r.agentId))
  },
  { immediate: true },
)

interface ShownWindow extends WindowView {
  color: string
  tip: string | undefined
}
interface ShownLine {
  key: string
  label: string | null
  title: string | null
  windows: ShownWindow[]
}
interface ShownRow {
  agentId: string
  name: string
  faded: boolean
  /** The lines of windows; `null` when the short word shows instead. */
  lines: ShownLine[] | null
  short: string
  shortTip: string | undefined
}

// Whether some line does not fit: then the whole panel shows rings only.
const compact = ref(false)
const panel = ref<HTMLElement | null>(null)
const copies = ref<HTMLElement[]>([])

/** Compares each line in full (its unseen copy) with the width the panel has inside. */
function measure() {
  const el = panel.value
  if (!el) {
    compact.value = false
    return
  }
  const style = getComputedStyle(el)
  const inner = el.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)
  compact.value = copies.value.some((copy) => copy.scrollWidth > inner)
}

let observer: ResizeObserver | null = null
watch(panel, (el) => {
  observer?.disconnect()
  observer = null
  if (el && typeof ResizeObserver !== 'undefined') {
    observer = new ResizeObserver(() => measure())
    observer.observe(el)
  }
})
onBeforeUnmount(() => observer?.disconnect())

const COLORS = { error: 'text-error', caution: 'text-caution', normal: 'text-rail-muted' }

function tipOf(parts: (string | null)[]): string | undefined {
  const shown = parts.filter((p): p is string => p !== null && p !== '')
  return shown.length === 0 ? undefined : texts.usageTip(shown)
}

/** What hovering says of a failed read: when the numbers are from, and why it failed. */
function failedTip(q: AgentQuota): string[] {
  if (!q.error) return []
  const updated = q.updatedAt === null ? [] : [texts.usageUpdated(formatClock(q.updatedAt))]
  return [...updated, reasonOf(q.error)]
}

function shownWindow(w: QuotaWindow, failed: string[]): ShownWindow {
  const view = windowView(w, now.value)
  const shown = compact.value ? [view.percent, view.countdown, view.time] : [view.time]
  return { ...view, color: COLORS[view.level], tip: tipOf([...shown, ...failed]) }
}

function shownRow(agentId: string, name: string): ShownRow {
  const q = usageState.quotas[agentId]
  const row: ShownRow = {
    agentId,
    name,
    faded: false,
    lines: null,
    short: texts.loading,
    shortTip: undefined,
  }
  if (!q || (q.quota === null && q.error === null)) return row
  const reason = q.error ? tipOf([reasonOf(q.error)]) : undefined
  if (q.quota === null) {
    const notSignedIn = q.error?.kind === 'not_signed_in'
    const short = notSignedIn ? texts.usageNotSignedIn : texts.usageUnavailable
    return { ...row, short, shortTip: reason }
  }
  const faded = q.error !== null
  const failed = faded ? failedTip(q) : []
  const lines: ShownLine[] = []
  // The windows of groups with no label share the line under the name; every other group has a
  // line of its own.
  const unlabelled = q.quota.groups.filter((g) => g.label === null).flatMap((g) => g.windows)
  if (unlabelled.length > 0) {
    const windows = unlabelled.map((w) => shownWindow(w, failed))
    lines.push({ key: '', label: null, title: null, windows })
  }
  for (const g of q.quota.groups) {
    if (g.label === null || g.windows.length === 0) continue
    const windows = g.windows.map((w) => shownWindow(w, failed))
    lines.push({ key: g.id, label: g.label, title: g.title, windows })
  }
  if (lines.length === 0) return { ...row, short: texts.usageUnavailable, shortTip: reason }
  return { ...row, faded, lines }
}

const shown = computed(() => rows.value.map((r) => shownRow(r.agentId, r.name)))
// What the lines hold changes with the data and the time: measured again once drawn.
watch(shown, () => nextTick(measure), { immediate: true })
</script>

<template>
  <section
    v-if="shown.length > 0"
    ref="panel"
    data-test="usage-panel"
    :aria-label="texts.usagePanel"
    :data-compact="String(compact)"
    class="relative shrink-0 border-t border-rail-line px-2.5 py-2"
  >
    <!-- Every line as it shows in full, unseen, unfocusable and out of the layout: measured to
         tell whether the panel must fold to rings. -->
    <div
      aria-hidden="true"
      class="pointer-events-none invisible absolute top-0 left-0 size-0 overflow-hidden"
    >
      <template v-for="row in shown" :key="row.agentId">
        <div
          v-for="line in row.lines ?? []"
          :key="line.key"
          ref="copies"
          class="absolute flex items-center gap-2.5 text-[11.5px] whitespace-nowrap tabular-nums"
        >
          <span v-if="line.label !== null">{{ line.label }}</span>
          <span v-for="w in line.windows" :key="w.id" class="inline-flex items-center gap-1">
            <span>{{ w.label }}</span>
            <span class="inline-block size-3.5 shrink-0" />
            <span>{{ w.percent }}</span>
            <span>{{ w.countdown }}</span>
          </span>
        </div>
      </template>
    </div>
    <div
      v-for="row in shown"
      :key="row.agentId"
      data-test="usage-row"
      :data-agent="row.agentId"
      class="flex flex-col gap-0.5 py-1"
    >
      <div data-test="usage-name" class="truncate text-[12px] text-rail-fg" :data-tip="row.name">
        {{ row.name }}
      </div>
      <template v-if="row.lines">
        <div
          v-for="line in row.lines"
          :key="line.key"
          data-test="usage-line"
          class="flex items-center gap-2.5 text-[11.5px] whitespace-nowrap tabular-nums"
        >
          <span
            v-if="line.label !== null"
            data-test="usage-group-label"
            class="text-rail-muted"
            :data-tip="line.title ?? line.label"
          >
            {{ line.label }}
          </span>
          <span
            v-for="w in line.windows"
            :key="w.id"
            data-test="usage-window"
            :data-window="w.id"
            tabindex="0"
            :data-tip="w.tip"
            class="inline-flex items-center gap-1 rounded focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            :class="w.color"
          >
            <span data-test="usage-window-label">{{ w.label }}</span>
            <UsageRing data-test="usage-ring" :bp="w.bp" :faded="row.faded" />
            <template v-if="!compact">
              <span data-test="usage-percent">{{ w.percent }}</span>
              <span data-test="usage-reset">{{ w.countdown }}</span>
            </template>
          </span>
        </div>
      </template>
      <span
        v-else
        data-test="usage-short"
        class="self-start rounded text-[11.5px] text-rail-faint focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
        tabindex="0"
        :data-tip="row.shortTip"
      >
        {{ row.short }}
      </span>
    </div>
  </section>
</template>
