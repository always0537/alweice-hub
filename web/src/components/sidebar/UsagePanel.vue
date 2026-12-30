<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import type { AgentQuota, MachineId, QuotaWindow } from '../../api'
import { machineOf, machineReady, machinesState } from '../../machines'
import { useNow } from '../../now'
import { kindOf, sessionsOf } from '../../sessions'
import { texts } from '../../texts'
import {
  askEmails,
  formatClock,
  keepMachines,
  keepQuotasOf,
  readPanelExpanded,
  reasonOf,
  savePanelExpanded,
  usageBlocks,
  usageRows,
  usageState,
  windowView,
  type UsageBlock,
  type UsageMachineState,
  type WindowView,
} from '../../usage'
import AgentLogo from '../ui/AgentLogo.vue'
import ExtraUsageNotice from '../ui/ExtraUsageNotice.vue'
import Icon from '../ui/Icon.vue'
import { shownSession } from '../../workspace/tabs'

const now = useNow(1000)

const machineRows = computed(() =>
  machinesState.order.map((machine) => {
    const st = sessionsOf(machine)
    const rows = usageRows(st.sessions, st.agents, usageState.kinds)
    return { machine, listed: st.sessions !== null, ids: rows.map((r) => r.agentId), rows }
  }),
)
const hasRows = computed(() => machineRows.value.some((x) => x.rows.length > 0))

watch(
  () =>
    machineRows.value
      .map((x) => (x.listed ? [x.machine, ...x.ids].join('\t') : x.machine))
      .join('\n'),
  () => {
    keepMachines(machinesState.order)
    for (const x of machineRows.value) if (x.listed) keepQuotasOf(x.machine, x.ids)
  },
  { immediate: true },
)

const askable = computed(() => machineRows.value.filter((x) => machineReady(x.machine)))
watch(
  [
    () => askable.value.map((x) => [x.machine, ...x.ids].join('\t')).join('\n'),
    () => usageState.emails,
  ],
  () => {
    for (const x of askable.value) void askEmails(x.machine, x.ids)
  },
  { immediate: true },
)

const route = useRoute()
const current = computed(() => {
  const shown = shownSession(route)
  if (shown === null) return null
  const { machine, id } = shown
  const agentId = sessionsOf(machine).sessions?.find((s) => s.id === id)?.agentId
  return agentId === undefined ? null : { machine, agentId }
})

function stateOf(m: MachineId): UsageMachineState {
  if (machineReady(m)) return 'ready'
  return machineOf(m)?.state === 'connected' ? 'incompatible' : 'offline'
}

const blocks = computed(() =>
  usageBlocks(
    machineRows.value.map((x) => ({
      id: x.machine,
      name: x.machine === 'local' ? texts.localMachine : (machineOf(x.machine)?.name ?? x.machine),
      state: stateOf(x.machine),
      rows: x.rows,
      kinds: Object.fromEntries((sessionsOf(x.machine).agents ?? []).map((a) => [a.id, a.kind])),
    })),
    usageState,
    current.value,
  ),
)
const expanded = ref(readPanelExpanded())
const drawn = computed(() => (expanded.value ? blocks.value : blocks.value.filter((b) => b.current)))

function toggle() {
  expanded.value = !expanded.value
  savePanelExpanded(expanded.value)
}

interface ShownWindow extends WindowView {
  tip: string | undefined
}
interface ShownLine {
  key: string
  label: string | null
  title: string | null
  windows: ShownWindow[]
}
interface ShownBlock {
  key: string
  members: UsageBlock['members']
  machine: MachineId
  agentId: string
  kind: string
  name: string
  labels: string[]
  merged: boolean
  current: boolean
  email: string | null
  faded: boolean
  lines: ShownLine[] | null
  short: string
  shortTip: string | undefined
}

const PERCENT_COLORS = { normal: 'text-rail-fg', caution: 'text-caution', error: 'text-error' }
const FILL_COLORS = { normal: 'bg-accent', caution: 'bg-caution', error: 'bg-error' }

function tipOf(parts: (string | null)[]): string | undefined {
  const shown = parts.filter((p): p is string => p !== null && p !== '')
  return shown.length === 0 ? undefined : texts.usageTip(shown)
}

function failedTip(q: AgentQuota): string[] {
  if (!q.error) return []
  const updated = q.updatedAt === null ? [] : [texts.usageUpdated(formatClock(q.updatedAt))]
  return [...updated, reasonOf(q.error)]
}

function shownWindow(w: QuotaWindow, failed: string[]): ShownWindow {
  const view = windowView(w, now.value)
  return { ...view, tip: tipOf([view.time, ...failed]) }
}

const SHORT_WORDS = {
  loading: texts.loading,
  not_signed_in: texts.usageNotSignedIn,
  unavailable: texts.usageUnavailable,
  offline: texts.usageOffline,
  incompatible: texts.usageIncompatible,
}

function shownBlock(b: UsageBlock): ShownBlock {
  const first = b.members[0]!
  const q = b.quota
  const block: ShownBlock = {
    key: b.key,
    members: b.members,
    machine: first.machine,
    agentId: first.agentId,
    kind: kindOf(first.agentId, first.machine),
    name: b.members.map((m) => m.name).join(' / '),
    labels: b.labels,
    merged: b.merged,
    current: b.current,
    email: b.email,
    faded: false,
    lines: null,
    short: SHORT_WORDS[b.short ?? 'unavailable'],
    shortTip: undefined,
  }
  const reason = q?.error ? tipOf([reasonOf(q.error)]) : undefined
  if (b.short !== null || q === null || q.quota === null) {
    const failed = b.short === 'not_signed_in' || b.short === 'unavailable'
    return { ...block, shortTip: failed ? reason : undefined }
  }
  const faded = q.error !== null
  const failed = faded ? failedTip(q) : []
  const lines: ShownLine[] = []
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
  if (lines.length === 0) return { ...block, shortTip: reason }
  return { ...block, faded, lines }
}

const shown = computed(() => drawn.value.map(shownBlock))
</script>

<template>
  <section
    v-if="hasRows"
    data-test="usage-panel"
    :aria-label="texts.usagePanel"
    class="flex max-h-[50%] min-h-0 shrink-0 flex-col border-t border-rail-line pb-1.5"
  >
    <button
      type="button"
      data-test="usage-toggle"
      :aria-expanded="expanded"
      class="flex w-full shrink-0 items-center justify-between px-2.5 pt-[7px] pb-1 text-[11px] font-medium tracking-[0.03em] text-rail-faint uppercase hover:text-rail-muted"
      @click="toggle"
    >
      <span>{{ texts.usagePanel }}</span>
      <Icon
        name="chevron"
        :size="11"
        class="shrink-0 transition-transform duration-150 motion-reduce:transition-none"
        :class="expanded ? 'rotate-90' : ''"
      />
    </button>
    <div v-if="shown.length > 0" data-test="usage-body" class="scroll-thin min-h-0 overflow-y-auto">
      <div
        v-for="(row, i) in shown"
        :key="row.key"
        data-test="usage-row"
        :data-agent="row.agentId"
        :data-machine="row.machine"
        class="flex flex-col px-2.5 pt-[5px] pb-1.5"
        :class="i > 0 ? 'border-t border-dashed border-rail-line' : ''"
      >
        <div class="mb-[5px] flex items-center gap-1.5 text-[12px] font-medium text-rail-fg">
          <AgentLogo :kind="row.kind" :size="13" />
          <span data-test="usage-name" class="min-w-0 flex-1 truncate" :data-tip="row.name">
            {{ row.name }}
          </span>
          <span
            v-for="(label, j) in row.merged ? [] : row.labels"
            :key="j"
            data-test="usage-machine"
            class="max-w-[50%] shrink-0 truncate text-[10.5px] font-normal text-rail-faint"
            :data-tip="label"
          >
            {{ label }}
          </span>
          <span
            v-if="expanded && row.current"
            data-test="usage-current"
            class="shrink-0 rounded border border-rail-line bg-rail-raise px-[5px] py-px text-[10px] font-normal text-rail-muted"
          >
            {{ texts.usageCurrent }}
          </span>
        </div>
        <div
          v-if="row.merged && row.labels.length > 0"
          data-test="usage-machines"
          class="-mt-[3px] mb-[5px] flex flex-wrap gap-x-1.5 pl-[19px]"
        >
          <span
            v-for="(label, j) in row.labels"
            :key="j"
            data-test="usage-machine"
            class="max-w-full truncate text-[10.5px] text-rail-faint"
            :data-tip="label"
          >
            {{ label }}
          </span>
        </div>
        <div
          v-if="row.email !== null"
          data-test="usage-email"
          class="-mt-[3px] mb-[5px] truncate pl-[19px] text-[11px] text-rail-muted"
          :data-tip="row.email"
        >
          {{ row.email }}
        </div>
        <ExtraUsageNotice :agents="row.members" class="mb-1.5 text-[11.5px] text-rail-muted" />
        <template v-if="row.lines">
          <template v-for="line in row.lines" :key="line.key">
            <div
              v-if="line.label !== null"
              data-test="usage-group-label"
              class="mt-[5px] mb-[3px] text-[11px] text-rail-muted"
              :data-tip="line.title ?? line.label"
            >
              {{ line.label }}
            </div>
            <div
              v-for="w in line.windows"
              :key="w.id"
              data-test="usage-window"
              :data-window="w.id"
              tabindex="0"
              :data-tip="w.tip"
              class="mb-1.5 flex flex-col gap-[3px] rounded last:mb-0 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent"
              :class="row.faded ? 'opacity-45' : ''"
            >
              <div class="flex items-baseline justify-between gap-2 text-[11.5px]">
                <span data-test="usage-window-label" class="min-w-0 truncate font-medium text-rail-muted">
                  {{ w.label }}
                </span>
                <span class="flex shrink-0 items-baseline gap-1.5 whitespace-nowrap tabular-nums">
                  <span data-test="usage-percent" class="font-medium" :class="PERCENT_COLORS[w.level]">
                    {{ w.percent }}
                  </span>
                  <span data-test="usage-reset" class="text-[11px] text-rail-faint">
                    {{ w.countdown }}
                  </span>
                </span>
              </div>
              <div class="h-[3.5px] w-full overflow-hidden rounded-full bg-rail-line">
                <div
                  data-test="usage-bar-fill"
                  class="h-full rounded-full"
                  :class="FILL_COLORS[w.level]"
                  :style="{ width: `${Math.min(w.bp, 10000) / 100}%` }"
                />
              </div>
            </div>
          </template>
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
    </div>
  </section>
</template>
