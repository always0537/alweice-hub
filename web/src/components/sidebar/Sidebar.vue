<script setup lang="ts">
// The sidebar: every conversation on Hub's list, grouped by working folder. Inside a folder the
// newest on the list comes first, and folders go by their newest conversation, so a conversation
// that is busy never jumps around. Search, the Needs you / Working filters and "next one that
// needs you" sit above the list; Agent settings, the theme and Sign out below. The address is the
// only "selected": the sidebar never keeps its own.
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import type { Session } from '../../api'
import { sessionsState, statusOf, titleOf, type SessionStatus } from '../../sessions'
import { signOut } from '../../signOut'
import { texts } from '../../texts'
import { useTheme } from '../../theme'
import { openAddExisting, openAgentSettings, openNewConversation } from '../../ui'
import { clampWidth, SIDEBAR_WIDTH } from '../../useSidebarLayout'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import StatusMark from '../ui/StatusMark.vue'
import DeleteConversation from './DeleteConversation.vue'
import { useCollapsedFolders } from './folders'
import SessionCard from './SessionCard.vue'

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

type Filter = 'all' | 'waiting' | 'working'
const filter = ref<Filter>('all')
const query = ref('')
const normalizedQuery = computed(() => query.value.trim().toLowerCase())
const filtering = computed(() => filter.value !== 'all' || normalizedQuery.value !== '')

const all = computed(() => sessionsState.sessions ?? [])

const basename = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p

interface Folder {
  cwd: string
  name: string
  list: Session[]
}

/** Groups by working folder. The list is newest first already, so each folder's first one is its
 *  newest, and folders come in the order of their newest. */
function grouped(list: Session[]): Folder[] {
  const folders = new Map<string, Session[]>()
  for (const s of list) folders.set(s.cwd, [...(folders.get(s.cwd) ?? []), s])
  return [...folders].map(([cwd, list]) => ({ cwd, name: basename(cwd), list }))
}

const visible = computed(() =>
  all.value.filter((s) => {
    if (filter.value !== 'all' && statusOf(s) !== filter.value) return false
    const q = normalizedQuery.value
    return !q || [titleOf(s), s.cwd, s.agentName].some((x) => x.toLowerCase().includes(q))
  }),
)
const folders = computed(() => grouped(visible.value))

/** Every conversation in the order the sidebar shows them, filters aside. */
const shownOrder = computed(() => grouped(all.value).flatMap((f) => f.list))
const countOf = (status: SessionStatus) => all.value.filter((s) => statusOf(s) === status).length
const waitingCount = computed(() => countOf('waiting'))
const workingCount = computed(() => countOf('working'))

const filters = computed(() => [
  { key: 'waiting' as const, label: texts.needsYou, count: waitingCount.value },
  { key: 'working' as const, label: texts.statusMark.working, count: workingCount.value },
])

function filterClass(key: Filter, count: number) {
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

/** Goes to the next conversation that needs you after the selected one, in the order shown,
 *  back to the first after the last. */
function nextWaiting() {
  const order = shownOrder.value
  const from = order.findIndex((s) => s.id === selectedId.value)
  for (let step = 1; step <= order.length; step++) {
    const s = order[(from + step + order.length) % order.length]!
    if (statusOf(s) === 'waiting' && s.id !== selectedId.value) {
      void router.push(`/sessions/${encodeURIComponent(s.id)}`)
      return
    }
  }
}

// Collapsed folders: remembered, dropped once a folder has no conversation left, and opened for
// the selected conversation (from the address, "next", or one just started or added).
const folderState = useCollapsedFolders()
watch(
  () => sessionsState.sessions,
  (list) => {
    if (list) folderState.keepOnly(new Set(list.map((s) => s.cwd)))
  },
  { immediate: true },
)
const selectedCwd = computed(() => all.value.find((s) => s.id === selectedId.value)?.cwd ?? null)
watch(
  () => `${selectedId.value}\n${selectedCwd.value ?? ''}`,
  () => {
    if (selectedCwd.value !== null) folderState.expand(selectedCwd.value)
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
      <Icon name="brand" class="mr-1 text-accent" />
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
    <!-- Temporary: the only way to the old Add existing dialog until PRD07-S5 merges it into
         New conversation and removes this button. -->
    <div class="-mt-1 px-4 pb-2">
      <button
        type="button"
        class="rounded-md px-1.5 py-0.5 text-xs text-rail-muted hover:bg-rail-raise hover:text-rail-fg"
        data-test="add-existing"
        @click="openAddExisting()"
      >
        {{ texts.addExisting }}
      </button>
    </div>

    <div class="flex flex-col gap-0.5 px-2.5 pb-2">
      <div class="relative mb-1 flex items-center">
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
        v-if="waitingCount > 0"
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
        v-else-if="filtering && visible.length === 0"
        class="px-3 py-6 text-center text-[13px] text-rail-muted"
        data-test="no-matching"
      >
        <p class="mb-2">{{ texts.noMatching }}</p>
        <Btn size="sm" data-test="reset-filters" @click="resetFilters">{{ texts.resetFilters }}</Btn>
      </div>

      <section v-for="f in folders" :key="f.cwd" class="mt-1.5" data-test="folder">
        <div class="group/folder flex h-7 items-center pr-1 text-[13px] font-medium text-rail-fg">
          <button
            type="button"
            class="flex h-full min-w-0 flex-1 items-center gap-1.5 rounded-md pl-1 text-left hover:bg-rail-raise"
            :aria-expanded="!folderState.isCollapsed(f.cwd)"
            :data-tip="f.cwd"
            data-test="folder-toggle"
            @click="folderState.toggle(f.cwd)"
          >
            <Icon
              name="chevron"
              :size="11"
              class="shrink-0 text-rail-faint transition-transform duration-150 motion-reduce:transition-none"
              :class="folderState.isCollapsed(f.cwd) ? '' : 'rotate-90'"
            />
            <Icon name="folder" :size="14" class="shrink-0 text-rail-faint" />
            <span class="min-w-0 truncate" data-test="folder-name">{{ f.name }}</span>
            <span
              v-if="folderState.isCollapsed(f.cwd)"
              class="shrink-0 font-mono text-[11px] font-normal text-rail-faint"
              >{{ f.list.length }}</span
            >
          </button>
          <button
            type="button"
            class="grid size-6 shrink-0 place-items-center rounded-md text-rail-muted opacity-0 group-focus-within/folder:opacity-100 group-hover/folder:opacity-100 hover:bg-rail-raise hover:text-rail-fg focus-visible:opacity-100 max-md:opacity-100"
            :aria-label="texts.newConversationIn(f.name)"
            :data-tip="texts.newConversationIn(f.name)"
            data-test="new-in-folder"
            @click="openNewConversation({ cwd: f.cwd })"
          >
            <Icon name="plus" :size="14" />
          </button>
        </div>
        <ul v-if="!folderState.isCollapsed(f.cwd)" class="flex flex-col gap-1.5 pt-0.5 pl-[22px]">
          <SessionCard
            v-for="s in f.list"
            :key="s.id"
            :session="s"
            :selected="s.id === selectedId"
            :now="now"
            @delete="deleting = s"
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
