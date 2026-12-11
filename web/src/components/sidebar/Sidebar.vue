<script setup lang="ts">
// The sidebar: every conversation on Hub's list, grouped by project (a git repo with its main
// checkout and worktrees, or a folder not in git) and, inside a project, by workspace (one working
// folder, shown with its branch), or by status, as the view options say; the pinned ones above
// them all. A project with a single workspace has no workspace layer. The order, the grouping,
// the counts, the status lights and which conversations need you all come from the tree
// `buildTree` (model.ts) works out; the sidebar does not sort or count anything itself. Search
// with the view options, the Needs you / Working filters and "next one that needs you" sit above
// the list; Agent settings, the theme and Sign out below. The address is the only "selected": the
// sidebar never keeps its own.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import type { Session } from '../../api'
import { openId, sessionsState, STATUS_ORDER } from '../../sessions'
import { signOut } from '../../signOut'
import { texts } from '../../texts'
import { useTheme } from '../../theme'
import { openAgentSettings, openNewConversation } from '../../ui'
import { clampWidth, SIDEBAR_WIDTH } from '../../useSidebarLayout'
import markColor from '../../assets/alweice-mark-small.svg'
import markWhite from '../../assets/alweice-mark-white.svg'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import StatusMark from '../ui/StatusMark.vue'
import DeleteConversation from './DeleteConversation.vue'
import GroupRow from './GroupRow.vue'
import { buildTree, type Filter, type Project, type StatusGroup } from './model'
import { usePrefs } from './prefs'
import SessionCard from './SessionCard.vue'
import ViewOptions from './ViewOptions.vue'

const width = defineModel<number>('width', { required: true })
const emit = defineEmits<{ collapse: [] }>()

const route = useRoute()
const router = useRouter()
const theme = useTheme()

const selectedId = computed(() =>
  route.path.startsWith('/sessions/') ? String(route.params.id) : '',
)

// The cards' relative times count from this, moved on every 30 seconds.
const now = ref(Date.now())
const tick = setInterval(() => (now.value = Date.now()), 30_000)
onBeforeUnmount(() => clearInterval(tick))

const filter = ref<Filter['status']>('all')
const query = ref('')
const filtering = computed(() => filter.value !== 'all' || query.value.trim() !== '')

const all = computed(() => sessionsState.sessions ?? [])

// The view preferences (grouping, sorting, which groups are collapsed), read once here.
const { prefs, setGroupBy, setSortBy, toggle, expand, keepOnly } = usePrefs()
const tree = computed(() =>
  buildTree(all.value, openId.value, prefs.value, { status: filter.value, query: query.value }),
)
// The tree's groups, typed by the grouping chosen.
const projects = computed(() =>
  prefs.value.groupBy === 'project' ? (tree.value.groups as Project[]) : [],
)
const statusGroups = computed(() =>
  prefs.value.groupBy === 'status' ? (tree.value.groups as StatusGroup[]) : [],
)

const filters = computed(() => [
  { key: 'waiting' as const, label: texts.needsYou, count: tree.value.counts.waiting },
  { key: 'working' as const, label: texts.statusMark.working, count: tree.value.counts.working },
])

function filterClass(key: Filter['status'], count: number) {
  if (filter.value === key) {
    return key === 'waiting' ? 'bg-waiting-tint text-waiting-ink' : 'bg-rail-active text-rail-fg'
  }
  if (key === 'waiting' && count > 0) return 'text-waiting hover:bg-rail-raise'
  return 'text-rail-muted hover:bg-rail-raise hover:text-rail-fg'
}

function resetFilters() {
  filter.value = 'all'
  query.value = ''
}

/** Goes to the next conversation that needs you after the selected one, in the order shown
 *  (filters aside), back to the first after the last. */
function nextWaiting() {
  const { order, waiting } = tree.value
  const from = order.indexOf(selectedId.value)
  const others = waiting.filter((id) => id !== selectedId.value)
  const next = others.find((id) => order.indexOf(id) > from) ?? others[0]
  if (next !== undefined) void router.push(`/sessions/${encodeURIComponent(next)}`)
}

/** The tooltip of a project's row: its folder's, or the repo's main checkout. */
function projectTip(p: Project): string {
  if (p.single) return p.single.tip
  const first = p.workspaces[0]?.cards[0]?.session
  return first ? (first.folder.repo?.root ?? first.cwd) : ''
}

// Collapsed groups: remembered, dropped once a group is no longer on the list, and opened for
// the selected conversation (from the address, "next", or one just started or added). The keys
// on the list come from the whole list, filters aside, so filtering never drops one; and those of
// the projects and workspaces from the list grouped by project, whatever the grouping shown, so
// grouping by status for a while keeps them.
const projectKeys = computed(
  () =>
    buildTree(
      all.value,
      null,
      { groupBy: 'project', sortBy: 'added', collapsed: [] },
      { status: 'all', query: '' },
    ).keysOf,
)
watch(
  () => {
    if (sessionsState.sessions === null) return null
    const present = new Set(['pinned', ...STATUS_ORDER.map((s) => `st:${s}`)])
    for (const keys of Object.values(projectKeys.value)) for (const k of keys) present.add(k)
    return [...present].sort().join('\n')
  },
  (present) => {
    if (present !== null) keepOnly(new Set(present.split('\n')))
  },
  { immediate: true },
)
// Watching the keys too, not the id alone: a conversation just started is on the address before
// it is on the list, and its groups open once it is.
const selectedKeys = computed(() => tree.value.keysOf[selectedId.value] ?? [])
watch(
  () => `${selectedId.value}\n${selectedKeys.value.join(',')}`,
  () => {
    if (selectedKeys.value.length > 0) expand(selectedKeys.value)
  },
  { immediate: true },
)

// Deleting, after asking.
const deleting = ref<Session | null>(null)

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

      <button
        v-for="f in filters"
        :key="f.key"
        type="button"
        class="flex h-8 w-full items-center gap-2.5 rounded-lg px-2.5 text-left text-[13px] transition-colors duration-100 motion-reduce:transition-none"
        :class="filterClass(f.key, f.count)"
        :aria-pressed="filter === f.key"
        :data-test="`filter-${f.key}`"
        @click="filter = filter === f.key ? 'all' : f.key"
      >
        <StatusMark :status="f.key" />
        <span class="flex-1">{{ f.label }}</span>
        <span class="font-mono text-[11px] opacity-80" data-test="filter-count">{{ f.count }}</span>
      </button>
      <button
        v-if="tree.counts.waiting > 0"
        type="button"
        class="flex h-7 items-center gap-1.5 rounded-lg px-2.5 pl-[30px] text-left text-xs text-waiting-ink hover:bg-rail-raise"
        data-test="next-waiting"
        @click="nextWaiting"
      >
        <span>{{ texts.nextNeedsYou }}</span>
        <Icon name="chevron" :size="12" />
      </button>
    </div>

    <div class="scroll-thin min-h-0 flex-1 overflow-y-auto px-2.5 pb-4">
      <template v-if="all.length === 0">
        <p
          v-if="sessionsState.hasAgents === false"
          class="px-2 py-2 text-[12.5px] text-rail-faint"
          data-test="sidebar-no-agents"
        >
          {{ texts.sidebarNoAgents }}
        </p>
        <p
          v-else-if="sessionsState.sessions === null || sessionsState.hasAgents === null"
          class="px-2 py-2 text-[12.5px] text-rail-faint"
          data-test="sessions-loading"
        >
          {{ texts.loading }}
        </p>
        <p v-else class="px-2 py-2 text-[12.5px] text-rail-faint" data-test="sidebar-no-sessions">
          {{ texts.sidebarNoConversations }}
        </p>
      </template>
      <div
        v-else-if="filtering && tree.pinned === null && tree.groups.length === 0"
        class="px-3 py-6 text-center text-[13px] text-rail-muted"
        data-test="no-matching"
      >
        <p class="mb-2">{{ texts.noMatching }}</p>
        <Btn size="sm" data-test="reset-filters" @click="resetFilters">{{ texts.resetFilters }}</Btn>
      </div>

      <section v-if="tree.pinned" class="mt-1.5" data-test="pinned">
        <GroupRow
          kind="pinned"
          :label="texts.pinned"
          :workspace="null"
          :collapsed="tree.pinned.collapsed"
          :count="tree.pinned.count"
          :worst="tree.pinned.worst"
          @toggle="toggle(tree.pinned.key)"
        >
          <template #icon>
            <Icon name="pinFilled" :size="14" class="shrink-0 text-rail-faint" />
          </template>
        </GroupRow>
        <ul v-if="!tree.pinned.collapsed" class="flex flex-col gap-1.5 pt-0.5 pl-[22px]">
          <SessionCard
            v-for="c in tree.pinned.cards"
            :key="c.session.id"
            :session="c.session"
            :status="c.status"
            :show-where="c.showWhere"
            :where="c.where"
            :selected="c.session.id === selectedId"
            :now="now"
            @delete="deleting = c.session"
          />
        </ul>
      </section>

      <section v-for="p in projects" :key="p.key" class="mt-1.5" data-test="project">
        <GroupRow
          kind="project"
          :label="p.title"
          :hint="p.hint"
          :tip="projectTip(p)"
          :workspace="p.single"
          :collapsed="p.collapsed"
          :count="p.count"
          :worst="p.worst"
          @toggle="toggle(p.key)"
        />
        <template v-if="!p.collapsed">
          <ul v-if="p.single" class="flex flex-col gap-1.5 pt-0.5 pl-[22px]">
            <SessionCard
              v-for="c in p.single.cards"
              :key="c.session.id"
              :session="c.session"
              :status="c.status"
              :show-where="c.showWhere"
              :where="c.where"
              :selected="c.session.id === selectedId"
              :now="now"
              @delete="deleting = c.session"
            />
          </ul>
          <div v-for="ws in p.workspaces" :key="ws.key" class="pl-3.5" data-test="workspace">
            <GroupRow
              kind="workspace"
              :label="ws.label"
              :tip="ws.tip"
              :workspace="ws"
              :collapsed="ws.collapsed"
              :count="ws.count"
              :worst="ws.worst"
              @toggle="toggle(ws.key)"
            />
            <ul v-if="!ws.collapsed" class="flex flex-col gap-1.5 pt-0.5 pl-[22px]">
              <SessionCard
                v-for="c in ws.cards"
                :key="c.session.id"
                :session="c.session"
                :status="c.status"
                :show-where="c.showWhere"
                :where="c.where"
                :selected="c.session.id === selectedId"
                :now="now"
                @delete="deleting = c.session"
              />
            </ul>
          </div>
        </template>
      </section>

      <section
        v-for="g in statusGroups"
        :key="g.key"
        class="mt-1.5"
        :data-status="g.status"
        data-test="status-group"
      >
        <GroupRow
          kind="status-group"
          :label="texts.statusMark[g.status]"
          :workspace="null"
          :collapsed="g.collapsed"
          :count="g.count"
          :worst="null"
          @toggle="toggle(g.key)"
        >
          <!-- The row's name says the status already. -->
          <template #icon><StatusMark :status="g.status" aria-hidden="true" /></template>
        </GroupRow>
        <ul v-if="!g.collapsed" class="flex flex-col gap-1.5 pt-0.5 pl-[22px]">
          <SessionCard
            v-for="c in g.cards"
            :key="c.session.id"
            :session="c.session"
            :status="c.status"
            :show-where="c.showWhere"
            :where="c.where"
            :selected="c.session.id === selectedId"
            :now="now"
            @delete="deleting = c.session"
          />
        </ul>
      </section>
    </div>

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

    <DeleteConversation v-if="deleting" :session="deleting" @close="deleting = null" />
  </aside>
</template>
