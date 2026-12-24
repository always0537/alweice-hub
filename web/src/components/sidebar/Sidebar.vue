<script setup lang="ts">
// The sidebar: every conversation on Hub's list, grouped by project (a git repo with its main
// checkout and worktrees, or a folder not in git) and, inside a project, by workspace (one working
// folder, shown with its branch), or by status, as the view options say; the pinned ones above
// them all. A project with a single workspace has no workspace layer. The order, the grouping,
// the counts and the status lights all come from the tree `buildTree` (model.ts) works out; the
// sidebar does not sort or count anything itself. Search with the view options sits above the
// list; Agent settings, Devices, Machines, Plugins, the theme, Lock now and Sign out below, and the
// agents' quota (`UsagePanel`) sits above the footer, outside the list's scrolling. The address is
// the only "selected": the sidebar never keeps its own.
//
// With other machines (PRD-33) the machines come first: this one, then the others in the order
// they were added, each with its title row and its own tree (`buildMachines`) under it. Without
// any, the list is this machine's tree alone, as it always was.
import { computed, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import type { MachineId, Session } from '../../api'
import { lockNow } from '../../lock'
import { useNow } from '../../now'
import { machineOf, machinesState } from '../../machines'
import { sessionsOf, sessionsState, shownSessions } from '../../sessions'
import { signOut } from '../../signOut'
import { texts } from '../../texts'
import { useTheme } from '../../theme'
import {
  openAgentSettings,
  openDevices,
  openMachines,
  openNewConversation,
  openPlugins,
} from '../../ui'
import { clampWidth, SIDEBAR_WIDTH } from '../../useSidebarLayout'
import markColor from '../../assets/alweice-mark-small.svg'
import markWhite from '../../assets/alweice-mark-white.svg'
import Icon from '../ui/Icon.vue'
import DeleteConversation from './DeleteConversation.vue'
import { useMachinePrefs } from './machinePrefs'
import MachineSection from './MachineSection.vue'
import { buildMachines, keysStillThere } from './model'
import { usePrefs } from './prefs'
import TreeGroups from './TreeGroups.vue'
import UsagePanel from './UsagePanel.vue'
import ViewOptions from './ViewOptions.vue'
import { shownSession } from '../../workspace/tabs'

const width = defineModel<number>('width', { required: true })
const emit = defineEmits<{ collapse: [] }>()

const route = useRoute()
const router = useRouter()
const theme = useTheme()

const selected = computed(() => shownSession(route))
const selectedId = computed(() => selected.value?.id ?? '')
const selectedOn = computed(() => selected.value?.machine ?? 'local')

// The cards' relative times count from this, moved on every 30 seconds.
const now = useNow(30_000)

const query = ref('')
const filtering = computed(() => query.value.trim() !== '')

// The view preferences (grouping, sorting, which groups are collapsed) and the machines
// collapsed, read once here.
const { prefs, setGroupBy, setSortBy, toggle, expand, keepOnly } = usePrefs()
const machinePrefs = useMachinePrefs()

/** Whether the machines are shown: only once there is another one. */
const layered = computed(() => machinesState.list.length > 0)
const machines = computed(() =>
  buildMachines(
    layered.value ? machinesState.order : ['local'],
    (m) => sessionsOf(m).sessions,
    shownSessions.value,
    prefs.value,
    { query: query.value },
    machinePrefs.collapsed.value,
  ),
)
/** This machine's tree, shown alone without other machines. */
const tree = computed(() => machines.value[0]!.tree)
// While searching, a machine with nothing found is left out, as a group is.
const shownMachines = computed(() =>
  machines.value.filter((x) => !filtering.value || x.count > 0),
)

function unusable(m: MachineId): boolean {
  const view = machineOf(m)
  return view !== null && (view.state === 'offline' || !view.compatible)
}

type Empty = 'noAgents' | 'loading' | 'none'
const EMPTY: Record<Empty, { test: string; text: string }> = {
  noAgents: { test: 'sidebar-no-agents', text: texts.sidebarNoAgents },
  loading: { test: 'sessions-loading', text: texts.loading },
  none: { test: 'sidebar-no-sessions', text: texts.sidebarNoConversations },
}

/**
 * What machine `m`'s list shows while it holds no conversation; `null` while it holds some. For
 * another machine, nothing while its list cannot be read (it says why on its title row), and no
 * "no agents" (its own hint says more).
 */
function emptyOf(m: MachineId): Empty | null {
  const st = sessionsOf(m)
  if ((st.sessions?.length ?? 0) > 0) return null
  if (m === 'local') {
    if (st.hasAgents === false) return 'noAgents'
    return st.sessions === null || st.hasAgents === null ? 'loading' : 'none'
  }
  if (st.sessions === null) return unusable(m) ? null : 'loading'
  return 'none'
}

// Collapsed groups: remembered, dropped once a group is no longer on its machine's list, and
// opened for the selected conversation (from the address, or one just started or added).
// Which keys are still there is worked out from the whole lists (`keysStillThere`); a machine
// whose list is not read yet keeps its own.
watch(
  () => {
    if (sessionsState.sessions === null) return null
    const lists = machinesState.order.map((m) => ({ machine: m, sessions: sessionsOf(m).sessions }))
    const present = keysStillThere(prefs.value.collapsed, lists, machinesState.loaded)
    return [...present].sort().join('\n')
  },
  (present) => {
    if (present !== null) keepOnly(new Set(present.split('\n')))
  },
  { immediate: true },
)
// The machines collapsed: those no longer on the list are dropped once it is read.
watch(
  () => (machinesState.loaded ? machinesState.order.join('\n') : null),
  (order) => {
    if (order !== null) machinePrefs.keepOnly(new Set(order.split('\n')))
  },
  { immediate: true },
)
// Watching the keys too, not the id alone: a conversation just started is on the address before
// it is on the list, and its groups (and its machine) open once it is.
const selectedKeys = computed(
  () =>
    machines.value.find((x) => x.machine === selectedOn.value)?.tree.keysOf[selectedId.value] ?? [],
)
watch(
  () => `${selectedOn.value}\n${selectedId.value}\n${selectedKeys.value.join(',')}`,
  () => {
    if (selectedKeys.value.length === 0) return
    expand(selectedKeys.value)
    machinePrefs.expand(selectedOn.value)
  },
  { immediate: true },
)

// Deleting, after asking.
const deleting = ref<{ session: Session; machine: MachineId } | null>(null)

const nextTheme = computed(() => (theme.value === 'monokai' ? 'light' : 'monokai'))
const toggleTheme = () => (theme.value = nextTheme.value)

// Resizing: drag the handle, or use the arrow keys, Home and End; a double click resets it.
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
  >
    <div class="flex h-12 shrink-0 items-center gap-1 px-4">
      <!-- The Alweice mark; next to the app name, so it says nothing of its own. The gradient one
           lacks contrast on the dark rail, so Monokai gets the white one. -->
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
      <div class="mb-1 flex items-center gap-1">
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
      <template v-if="!layered">
        <p
          v-if="emptyOf('local')"
          class="px-2 py-2 text-[12.5px] text-rail-faint"
          :data-test="EMPTY[emptyOf('local')!].test"
        >
          {{ EMPTY[emptyOf('local')!].text }}
        </p>
        <div
          v-else-if="filtering && tree.pinned === null && tree.groups.length === 0"
          class="px-3 py-6 text-center text-[13px] text-rail-muted"
          data-test="no-matching"
        >
          <p>{{ texts.noMatching }}</p>
        </div>
        <TreeGroups
          :tree="tree"
          :group-by="prefs.groupBy"
          machine="local"
          :selected-id="selectedOn === 'local' ? selectedId : ''"
          :now="now"
          :dimmed="false"
          @toggle="toggle"
          @delete="(session) => (deleting = { session, machine: 'local' })"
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
            :selected-id="selectedOn === x.machine ? selectedId : ''"
            :now="now"
            :dimmed="unusable(x.machine)"
            @toggle="toggle"
            @delete="(session) => (deleting = { session, machine: x.machine })"
          />
        </MachineSection>
      </template>
    </div>

    <UsagePanel />

    <div class="flex items-center gap-0.5 border-t border-rail-line px-2.5 py-2">
      <button
        type="button"
        :class="footBtn"
        :aria-label="texts.agentSettings"
        :data-tip="texts.agentSettings"
        data-test="agent-settings"
        @click="openAgentSettings()"
      >
        <Icon name="settings" />
      </button>
      <button
        type="button"
        :class="footBtn"
        :aria-label="texts.devices"
        :data-tip="texts.devices"
        data-test="devices"
        @click="openDevices()"
      >
        <Icon name="devices" />
      </button>
      <button
        type="button"
        :class="footBtn"
        :aria-label="texts.machines"
        :data-tip="texts.machines"
        data-test="machines"
        @click="openMachines()"
      >
        <Icon name="server" />
      </button>
      <button
        type="button"
        :class="footBtn"
        :aria-label="texts.plugins"
        :data-tip="texts.plugins"
        data-test="plugins"
        @click="openPlugins()"
      >
        <Icon name="plug" />
      </button>
      <button
        type="button"
        :class="footBtn"
        :aria-label="texts.colorTheme"
        :data-tip="texts.themeName[nextTheme]"
        data-test="theme"
        @click="toggleTheme"
      >
        <Icon :name="theme === 'monokai' ? 'sun' : 'moon'" />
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
      <button
        type="button"
        :class="footBtn"
        :aria-label="texts.signOut"
        :data-tip="texts.signOut"
        data-test="sign-out"
        @click="signOut(router)"
      >
        <Icon name="signOut" />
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
  </aside>
</template>
