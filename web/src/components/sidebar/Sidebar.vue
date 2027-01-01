<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import type { MachineId, Session } from '../../api'
import {
  canDragOut,
  dragOutOfSidebar,
  dragOverNoTeam,
  dragOverSidebar,
  dropOnNoTeam,
  isOverNoTeam,
} from '../../conversationDrag'
import { lockNow } from '../../lock'
import { useNow } from '../../now'
import { machineOf, machinesState, machineUnusable } from '../../machines'
import { isFirstReadGoing, scheduleOf, schedulesState } from '../../schedules'
import { sessionsOf, sessionsState, shownSessions } from '../../sessions'
import { knownTerminals } from '../../terminals'
import { texts } from '../../texts'
import { useTheme } from '../../theme'
import { openNewConversation, openSettings, ui } from '../../ui'
import { clampWidth, SIDEBAR_WIDTH } from '../../useSidebarLayout'
import markColor from '../../assets/alweice-mark-small.svg'
import markWhite from '../../assets/alweice-mark-white.svg'
import EndTerminal from '../terminal/EndTerminal.vue'
import Icon from '../ui/Icon.vue'
import DeleteConversation from './DeleteConversation.vue'
import { useMachinePrefs } from './machinePrefs'
import MachineSection from './MachineSection.vue'
import {
  buildMachines,
  keysStillThere,
  placeOf,
  placeOfSchedule,
  type Place,
  type StillRunning,
} from './model'
import { usePrefs } from './prefs'
import TreeGroups from './TreeGroups.vue'
import UsagePanel from './UsagePanel.vue'
import ViewOptions from './ViewOptions.vue'
import { shownListedTab } from '../../workspace/tabs'

const width = defineModel<number>('width', { required: true })
const emit = defineEmits<{ collapse: [] }>()

const route = useRoute()
const theme = useTheme()

const selected = computed(() => shownListedTab(route))

const now = useNow(30_000)

const query = ref('')
const filtering = computed(() => query.value.trim() !== '')

const { prefs, setGroupBy, setSortBy, toggle, expand, keepOnly } = usePrefs()
const machinePrefs = useMachinePrefs()

const layered = computed(() => machinesState.list.length > 0)
const machines = computed(() =>
  buildMachines(
    layered.value ? machinesState.order : ['local'],
    (m) => sessionsOf(m).sessions,
    shownSessions.value,
    prefs.value,
    { query: query.value },
    machinePrefs.collapsed.value,
    knownTerminals,
    schedulesState.list ?? [],
    machinesState.loaded,
  ),
)
const tree = computed(() => machines.value[0]!.tree)
const shownMachines = computed(() =>
  machines.value.filter((x) => !filtering.value || x.count > 0),
)

type Empty = 'noAgents' | 'loading' | 'none'
const EMPTY: Record<Empty, { test: string; text: string }> = {
  noAgents: { test: 'sidebar-no-agents', text: texts.sidebarNoAgents },
  loading: { test: 'sessions-loading', text: texts.loading },
  none: { test: 'sidebar-no-sessions', text: texts.sidebarNoConversations },
}

const hasSchedules = (m: MachineId) => {
  const listed = machines.value.find((x) => x.machine === m)
  return listed !== undefined && Object.keys(listed.tree.keysOfSchedules).length > 0
}

function emptyOf(m: MachineId): Empty | null {
  const empty = emptyOfConversations(m)
  return empty === 'none' && hasSchedules(m) ? null : empty
}

function emptyOfConversations(m: MachineId): Empty | null {
  const st = sessionsOf(m)
  if ((st.sessions?.length ?? 0) > 0 || (knownTerminals(m)?.length ?? 0) > 0) return null
  if (m === 'local') {
    if (st.hasAgents === false) return 'noAgents'
    return st.sessions === null || st.hasAgents === null ? 'loading' : 'none'
  }
  if (st.sessions === null) return machineUnusable(m) ? null : 'loading'
  return 'none'
}

watch(
  () => {
    if (sessionsState.sessions === null) return null
    const lists = machinesState.order.map((m) => ({
      machine: m,
      sessions: sessionsOf(m).sessions,
      terminals: knownTerminals(m),
    }))
    const { collapsed, expanded } = prefs.value
    const present = keysStillThere(
      [...collapsed, ...expanded],
      lists,
      machinesState.loaded,
      schedulesState.list,
    )
    return [...present].sort().join('\n')
  },
  (present) => {
    if (present !== null) keepOnly(new Set(present.split('\n')))
  },
  { immediate: true },
)
watch(
  () => (machinesState.loaded ? machinesState.order.join('\n') : null),
  (order) => {
    if (order !== null) machinePrefs.keepOnly(new Set(order.split('\n')))
  },
  { immediate: true },
)
const selectedPlace = computed(() =>
  selected.value === null ? null : placeOf(machines.value, selected.value),
)
function openGroups({ machine, groups }: Place) {
  expand(groups)
  machinePrefs.expand(machine)
}
watch(
  () => {
    const place = selectedPlace.value
    return JSON.stringify([selected.value, place?.machine, place?.groups])
  },
  () => {
    if (selectedPlace.value !== null) openGroups(selectedPlace.value)
  },
  { immediate: true },
)
watch(
  () => JSON.stringify([selected.value, selectedPlace.value?.team]),
  () => {
    const place = selectedPlace.value
    if (place === null || place.team === null) return
    openGroups(place)
    expand([place.team])
  },
  { immediate: true },
)

function placeOfOpenSchedule(): Place | null {
  const schedule = ui.dialog === 'schedule' ? scheduleOf(ui.schedule ?? '') : null
  if (schedule === null) return null
  const { id, machine, session } = schedule
  const own = placeOfSchedule(machines.value, id)
  if (own !== null || session === null) return own
  return placeOf(machines.value, { kind: 'session', machine, id: session })
}
watch(
  () => JSON.stringify([ui.schedule, placeOfOpenSchedule()]),
  () => {
    const place = placeOfOpenSchedule()
    if (place === null) return
    openGroups(place)
    if (place.team !== null) expand([place.team])
  },
  { immediate: true },
)

const deleting = ref<{ session: Session; machine: MachineId } | null>(null)

const ending = ref<StillRunning | null>(null)

const resizing = ref(false)

function startResize(e: PointerEvent) {
  if (e.button !== 0) return
  e.preventDefault()
  const handle = e.currentTarget as HTMLElement
  const startX = e.clientX
  const startWidth = width.value
  handle.setPointerCapture(e.pointerId)
  resizing.value = true
  document.body.classList.add('cursor-col-resize', 'select-none')
  const move = (ev: PointerEvent) => (width.value = clampWidth(startWidth + ev.clientX - startX))
  const end = () => {
    resizing.value = false
    document.body.classList.remove('cursor-col-resize', 'select-none')
    handle.removeEventListener('pointermove', move)
    handle.removeEventListener('pointerup', end)
    handle.removeEventListener('pointercancel', end)
  }
  handle.addEventListener('pointermove', move)
  handle.addEventListener('pointerup', end)
  handle.addEventListener('pointercancel', end)
}

function onResizeKey(e: KeyboardEvent) {
  const next = {
    ArrowLeft: width.value - 16,
    ArrowRight: width.value + 16,
    Home: SIDEBAR_WIDTH.min,
    End: SIDEBAR_WIDTH.max,
  }[e.key]
  if (next === undefined) return
  e.preventDefault()
  width.value = clampWidth(next)
}

const iconBtn =
  'grid size-7 shrink-0 place-items-center rounded-md text-rail-muted hover:bg-rail-raise hover:text-rail-fg'
const footBtn =
  'inline-grid size-8 place-items-center rounded-md text-rail-muted transition-colors duration-100 hover:bg-rail-raise hover:text-rail-fg motion-reduce:transition-none'
</script>

<template>
  <aside
    :aria-label="texts.conversations"
    class="relative flex min-h-0 flex-col border-r border-rail-line bg-rail text-rail-fg"
    data-test="sidebar"
    @dragover="dragOverSidebar"
    @dragleave="dragOutOfSidebar"
  >
    <div class="flex h-12 shrink-0 items-center gap-1 px-4">
      <img
        :src="theme === 'light' ? markColor : markWhite"
        alt=""
        width="18"
        height="18"
        class="mr-1 shrink-0"
        data-test="brand-logo"
      />
      <span class="min-w-0 flex-1 truncate text-[14px] font-semibold">{{ texts.appName }}</span>
      <button
        type="button"
        :class="iconBtn"
        :aria-label="texts.newConversation"
        :data-tip="texts.newConversation"
        data-test="new-session"
        @click="openNewConversation()"
      >
        <Icon name="plus" />
      </button>
      <button
        type="button"
        :class="[iconBtn, '-mr-1.5 max-md:hidden']"
        :aria-label="texts.hideSidebar"
        :data-tip="texts.hideSidebar"
        data-test="hide-sidebar"
        @click="emit('collapse')"
      >
        <Icon name="sidebar" />
      </button>
    </div>

    <div class="flex flex-col gap-0.5 px-2.5 pb-2">
      <div class="relative mb-1 flex items-center gap-1">
        <div
          v-if="canDragOut"
          class="absolute inset-0 z-10 grid place-items-center rounded-lg border border-dashed text-[13px]"
          :class="
            isOverNoTeam
              ? 'border-accent bg-accent text-accent-ink'
              : 'border-accent bg-rail text-rail-fg'
          "
          data-test="drop-out-of-team"
          @dragover="dragOverNoTeam"
          @drop="dropOnNoTeam"
        >
          {{ texts.removeFromTeam }}
        </div>
        <div class="relative flex min-w-0 flex-1 items-center">
          <Icon
            name="search"
            :size="15"
            class="pointer-events-none absolute left-2.5 text-rail-faint"
          />
          <input
            v-model="query"
            type="search"
            :placeholder="texts.searchConversations"
            :aria-label="texts.searchConversations"
            class="h-8 w-full rounded-lg border border-transparent bg-rail-raise pr-7 pl-8 text-[13px] text-rail-fg placeholder:text-rail-faint focus:border-accent"
            data-test="search"
          />
          <button
            v-if="query"
            type="button"
            class="absolute right-1 grid size-6 place-items-center rounded-sm text-rail-muted hover:bg-rail-active hover:text-rail-fg"
            :aria-label="texts.clearSearch"
            :data-tip="texts.clearSearch"
            data-test="clear-search"
            @click="query = ''"
          >
            <Icon name="close" :size="13" />
          </button>
        </div>
        <ViewOptions :prefs="prefs" @group-by="setGroupBy" @sort-by="setSortBy" />
      </div>
    </div>

    <div class="scroll-thin min-h-0 flex-1 overflow-y-auto px-2.5 pb-4">
      <p
        v-if="isFirstReadGoing()"
        class="px-2 py-2 text-[12.5px] text-rail-faint"
        :data-test="EMPTY.loading.test"
      >
        {{ EMPTY.loading.text }}
      </p>
      <template v-else-if="!layered">
        <p
          v-if="emptyOf('local')"
          class="px-2 py-2 text-[12.5px] text-rail-faint"
          :data-test="EMPTY[emptyOf('local')!].test"
        >
          {{ EMPTY[emptyOf('local')!].text }}
        </p>
        <div
          v-else-if="filtering && machines[0]!.count === 0"
          class="px-3 py-6 text-center text-[13px] text-rail-muted"
          data-test="no-matching"
        >
          <p>{{ texts.noMatching }}</p>
        </div>
        <TreeGroups
          :tree="tree"
          :group-by="prefs.groupBy"
          machine="local"
          :selected="selected"
          :now="now"
          @toggle="toggle"
          @delete="(card) => (deleting = card)"
          @still-running="(terminal) => (ending = terminal)"
        />
      </template>
      <template v-else>
        <div
          v-if="filtering && shownMachines.length === 0"
          class="px-3 py-6 text-center text-[13px] text-rail-muted"
          data-test="no-matching"
        >
          <p>{{ texts.noMatching }}</p>
        </div>
        <MachineSection
          v-for="x in shownMachines"
          :key="x.machine"
          :machine="x.machine"
          :view="machineOf(x.machine)"
          :collapsed="x.collapsed"
          :count="x.count"
          :worst="x.worst"
          @toggle="machinePrefs.toggle(x.machine)"
        >
          <p
            v-if="emptyOf(x.machine)"
            class="px-2 py-2 text-[12.5px] text-rail-faint"
            :data-test="EMPTY[emptyOf(x.machine)!].test"
          >
            {{ EMPTY[emptyOf(x.machine)!].text }}
          </p>
          <TreeGroups
            :tree="x.tree"
            :group-by="prefs.groupBy"
            :machine="x.machine"
            :selected="selected"
            :now="now"
            @toggle="toggle"
            @delete="(card) => (deleting = card)"
            @still-running="(terminal) => (ending = terminal)"
          />
        </MachineSection>
      </template>
    </div>

    <UsagePanel />

    <div class="flex items-center justify-between border-t border-rail-line px-2.5 py-2">
      <button
        type="button"
        class="inline-flex h-8 items-center gap-2 rounded-md px-2 text-[13px] text-rail-muted transition-colors duration-100 hover:bg-rail-raise hover:text-rail-fg motion-reduce:transition-none"
        data-test="settings"
        @click="openSettings()"
      >
        <Icon name="settings" />
        {{ texts.settings }}
      </button>
      <button
        type="button"
        :class="footBtn"
        :aria-label="texts.lockNow"
        :data-tip="texts.lockNow"
        data-test="lock-now"
        @click="lockNow()"
      >
        <Icon name="lock" />
      </button>
    </div>
    <div
      role="separator"
      aria-orientation="vertical"
      tabindex="0"
      :aria-label="texts.resizeSidebar"
      :aria-valuenow="width"
      :aria-valuemin="SIDEBAR_WIDTH.min"
      :aria-valuemax="SIDEBAR_WIDTH.max"
      :data-tip="texts.resizeSidebar"
      class="group/handle absolute inset-y-0 -right-1 z-10 w-2 cursor-col-resize max-md:hidden"
      data-test="resize"
      @pointerdown="startResize"
      @dblclick="width = SIDEBAR_WIDTH.initial"
      @keydown="onResizeKey"
    >
      <span
        class="absolute inset-y-0 left-1/2 w-0.5 -translate-x-1/2 bg-accent transition-opacity duration-100 group-hover/handle:opacity-100 group-focus-visible/handle:opacity-100 motion-reduce:transition-none"
        :class="resizing ? 'opacity-100' : 'opacity-0'"
      />
    </div>

    <DeleteConversation
      v-if="deleting"
      :session="deleting.session"
      :machine="deleting.machine"
      @close="deleting = null"
    />
    <EndTerminal v-if="ending" v-bind="ending" @close="ending = null" />
  </aside>
</template>
