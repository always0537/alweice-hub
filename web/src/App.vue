<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import AgentSettings from './components/dialogs/AgentSettings.vue'
import Devices from './components/dialogs/Devices.vue'
import Machines from './components/dialogs/Machines.vue'
import NewConversation from './components/dialogs/NewConversation.vue'
import PasskeyPrompt from './components/dialogs/PasskeyPrompt.vue'
import EmptyState from './components/EmptyState.vue'
import CloseQuestion from './components/files/CloseQuestion.vue'
import LocalUpdating from './components/LocalUpdating.vue'
import LockScreen from './components/LockScreen.vue'
import PasskeyUnlock from './components/PasskeyUnlock.vue'
import Sidebar from './components/sidebar/Sidebar.vue'
import FileTabPage from './components/workspace/FileTabPage.vue'
import NarrowBar from './components/workspace/NarrowBar.vue'
import RightPanel from './components/workspace/RightPanel.vue'
import TabBar from './components/workspace/TabBar.vue'
import Btn from './components/ui/Btn.vue'
import Toast from './components/ui/Toast.vue'
import Tooltip from './components/ui/Tooltip.vue'
import { reloadForProxy } from './api'
import { useCommands } from './commands'
import { startConversationCache } from './conversations'
import { eventsState } from './events'
import { startEdits } from './files/edit/drafts'
import { hasText, losesWords, mayClose, saysNoHub } from './files/edit/tabEdits'
import { startFileTabs } from './files/fileTabs'
import './files/registerViewers'
import './files/registerTreeActions'
import './files/registerUploadActions'
import './files/registerPasteActions'
import './files/registerTransferActions'
import { conversationGone, trackGone } from './gone'
import { localUpdateState } from './localUpdate'
import { lockState } from './lock'
import { connectAgain, resetNotifications } from './notifications'
import { session } from './session'
import { sessionsOf, watchSignIn } from './sessions'
import { machinesState } from './machines'
import { selectedMachine, selectedSessionId } from './selected'
import { loadState } from './state'
import { texts } from './texts'
import { closeDialog, setDrawer, setRightDrawer, ui } from './ui'
import { useSidebarLayout } from './useSidebarLayout'
import {
  fitLastList,
  fitLayout,
  fitLists,
  focusContent,
  listsWidth,
  rightPanel,
  type Side,
  windowWidth,
} from './workspace/layout'
import {
  activeTab,
  fileLinkState,
  setCloseGuard,
  startTabs,
  steppingOver,
  tabKey,
  waitingElsewhere,
} from './workspace/tabs'
import { paneWidths, severalPanes } from './files/extraPanes'
import { startRetarget } from './files/manage'
import { startFilePanel } from './files/panel'
import { startTransfersView } from './files/transfersView'
import { startTrashView } from './files/trashView'
import { startPathLinks } from './files/pathLinks'

const router = useRouter()
const route = useRoute()

const { width, collapsed } = useSidebarLayout()

const sidebarSide = () => ({ open: !collapsed.value, width: width.value })
const filesWidth = computed(() =>
  severalPanes.value
    ? listsWidth(windowWidth(), sidebarSide(), paneWidths.value)
    : rightPanel.width,
)

/** The columns on a wide screen: the sidebar and the files panel where open, the main area. */
const railCols = computed(() =>
  [
    collapsed.value ? null : `${width.value}px`,
    'minmax(0,1fr)',
    rightPanel.open ? `${filesWidth.value}px` : null,
  ]
    .filter((c) => c !== null)
    .join(' '),
)

/**
 * Keeps the main area wide enough (`fitLayout`): `changed` is the side just opened or widened,
 * `null` for the window resized or the page loaded.
 */
function fit(changed: 'left' | 'right' | null) {
  if (severalPanes.value) {
    const out = fitLists(window.innerWidth, sidebarSide(), rightPanel.open, changed)
    collapsed.value = !out.left.open
    width.value = out.left.width
    rightPanel.open = out.open
  } else apply(fitLayout(window.innerWidth, sidebarSide(), { ...rightPanel }, changed))
}
function apply(out: { left: Side; right: Side }) {
  collapsed.value = !out.left.open
  width.value = out.left.width
  rightPanel.open = out.right.open
  rightPanel.width = out.right.width
}
watch(width, () => fit('left'))
watch(collapsed, (now) => {
  if (!now) fit('left')
})
watch(
  () => rightPanel.width,
  () => fit('right'),
)
watch(
  () => rightPanel.open,
  (open) => {
    if (open) fit('right')
  },
)
const onResize = () => fit(null)
window.addEventListener('resize', onResize)
onBeforeUnmount(() => window.removeEventListener('resize', onResize))

/** Signed-in users belong on the app's pages, everyone else on /login. */
function placeByState() {
  if (session.phase !== 'ready') return
  if (!session.signedIn && route.path !== '/login') router.replace('/login')
  else if (session.signedIn && route.path === '/login') router.replace('/')
}

/**
 * Signed in and locked: the lock screen is the whole page. The address stays, so unlocking
 * returns to it.
 */
const locked = computed(() => session.phase === 'ready' && session.signedIn && lockState.locked)

/**
 * Signed in, not locked and the core answering: the sidebar and the conversation area. They also
 * stay while the core cannot be reached and the current tab is a file being edited, which says so
 * itself and can be typed into (PRD-40 decision 19).
 */
const workspace = computed(
  () =>
    (session.phase === 'ready' || (session.phase === 'unreachable' && hasText(activeTab.value))) &&
    session.signedIn &&
    !lockState.locked &&
    route.path !== '/login',
)

const sessionId = computed(() => selectedSessionId(route))
const machine = computed(() => selectedMachine(route))

/**
 * What the main area shows. The current tab when it is a file: its address may come later, or not
 * at all while the core cannot be reached. Otherwise what the address says: the empty state on /,
 * Loading… until the list is there, then the conversation. An address whose conversation is not on
 * the list once the list is there shows the empty state and stays as it is; a conversation open as
 * a tab that goes meanwhile closes its tab, and the address moves to the tab next to it or to /
 * (workspace/tabs.ts). A file's address shows Loading… while its code is read, "This link no longer works." when the
 * code does not work (or is another machine's), the empty state once its machine is removed. Of a
 * tab another window may have, Loading… shows until it is known, and the empty state when it does.
 * /agents draws nothing: it opens Agent settings and goes to /.
 */
const content = computed(() => {
  if (activeTab.value?.kind === 'file') return 'file'
  if (waitingElsewhere.value || steppingOver.value) return 'loading'
  if (route.path === '/') return 'empty'
  if (typeof route.params.code === 'string') {
    const m = typeof route.params.machine === 'string' ? route.params.machine : 'local'
    if (machinesState.loaded && !machinesState.order.includes(m)) return 'empty'
    if (fileLinkState.state === 'gone') return 'link-gone'
    return fileLinkState.state === 'none' && activeTab.value === null ? 'empty' : 'loading'
  }
  if (sessionId.value === null) return 'address'
  // Another machine not (or no longer) on the list: its conversation is gone too.
  if (machinesState.loaded && !machinesState.order.includes(machine.value)) return 'empty'
  const list = sessionsOf(machine.value).sessions
  if (list === null) return 'loading'
  const listed = list.some((s) => s.id === sessionId.value)
  return listed && activeTab.value !== null ? 'page' : 'empty'
})

// "That conversation no longer exists." (gone.ts) until the address moves on; the tabs and the
// address follow each other, and a conversation gone closes, also while locked
// (workspace/tabs.ts).
trackGone(router)
startTabs(router)
setCloseGuard(mayClose)
onBeforeUnmount(() => setCloseGuard(null))
// Only then: a browser told to ask does so every time the page is loaded again.
const onLeave = (e: BeforeUnloadEvent) => {
  if (losesWords()) e.preventDefault()
}
window.addEventListener('beforeunload', onLeave)
onBeforeUnmount(() => window.removeEventListener('beforeunload', onLeave))
startFileTabs()
startFilePanel()
// After the lists kept are back: the page loaded is fitted on mount.
watch(severalPanes, (several) => {
  if (several) fit('right')
  else apply(fitLastList(window.innerWidth, sidebarSide(), { ...rightPanel }))
})
startTrashView()
startTransfersView(router)
startRetarget()
startPathLinks()

watch(() => [session.phase, session.signedIn, route.path], placeByState)
// Picking a conversation or a file on a narrow screen closes the drawer it was picked in, also
// when the file's address cannot be had.
watch(
  // One text: a new array would count as a change whenever anything about the tab changes.
  () => `${route.fullPath} ${activeTab.value ? tabKey(activeTab.value) : ''}`,
  () => {
    const fromRight = ui.rightDrawer
    setDrawer(false)
    setRightDrawer(false)
    if (fromRight) focusContent()
  },
)
watchSignIn()
// The conversation cache starts every time the sign-in is ready and unlocked: signing out or
// locking stops it (in `resetSessions()`), and App is not mounted again on signing back in or
// unlocking (PRD-14, PRD-27). The Hub's command list is read then too (only once signed in: a 401
// would sign out), quietly: a read that failed is tried again when a command is typed (PRD-21).
// And this browser's push subscription goes to the sign-in, when it turned notifications on
// (PRD-25 decision 15). What this window kept of files being edited is there again (PRD-40).
watch(
  () => session.signedIn && session.phase === 'ready' && !lockState.locked,
  (ready) => {
    if (!ready) return
    // First, and so before a file's tab is mounted: a file opened from now on waits for its draft.
    void startEdits()
    void connectAgain()
    startConversationCache()
    useCommands()
      .load({ quiet: true })
      .catch(() => {})
  },
  { immediate: true },
)
// Signing out (also from the lock screen) forgets what this page knew about notifications.
watch(
  () => session.signedIn,
  (signedIn) => {
    if (!signedIn) resetNotifications()
  },
)
onMounted(async () => {
  fit(null)
  await router.isReady()
  await loadState()
})
</script>

<template>
  <LockScreen v-if="locked">
    <template #passkey="{ unlocked, fail }">
      <PasskeyUnlock :unlocked="unlocked" :fail="fail" />
    </template>
  </LockScreen>
  <div
    v-else-if="workspace"
    class="grid h-dvh grid-cols-[minmax(0,1fr)] bg-bg text-fg md:grid-cols-(--rail-cols)"
    :style="{ '--rail-cols': railCols }"
  >
    <Sidebar
      v-model:width="width"
      class="max-md:fixed max-md:inset-y-0 max-md:left-0 max-md:z-30 max-md:w-[min(300px,86vw)] max-md:shadow-drawer motion-safe:max-md:transition-[translate,visibility] motion-safe:max-md:duration-200"
      :class="[ui.drawer ? '' : 'max-md:invisible max-md:-translate-x-full', collapsed ? 'md:hidden' : '']"
      @collapse="collapsed = true"
    />
    <div
      v-if="ui.drawer"
      class="fixed inset-0 z-[25] bg-scrim md:hidden"
      aria-hidden="true"
      data-test="scrim"
      @click="setDrawer(false)"
    />

    <main class="flex min-h-0 min-w-0 flex-col">
      <p
        v-if="eventsState.reconnecting && !localUpdateState.waiting && !saysNoHub(activeTab)"
        role="status"
        class="shrink-0 border-b border-error-border bg-error-tint px-4 py-1.5 text-center text-[13px] text-error"
        data-test="reconnecting"
      >
        {{ texts.connectionLost }}
      </p>
      <!-- One of the two shows: the tab bar on a wide screen, the narrow bar otherwise. The
           narrow bar comes last, right above the content: its rename error sits between. -->
      <TabBar :collapsed="collapsed" @show-sidebar="collapsed = false" />
      <NarrowBar />
      <div
        id="workspace-content"
        tabindex="-1"
        class="flex min-h-0 min-w-0 flex-1 flex-col focus:outline-none"
        data-test="content"
      >
        <p
          v-if="conversationGone && (content === 'page' || content === 'file')"
          role="status"
          class="shrink-0 px-6 pt-6 text-center text-[13.5px] text-muted"
          data-test="conversation-gone"
        >
          {{ texts.conversationGone }}
        </p>
        <!-- A conversation and a file scroll themselves. -->
        <RouterView v-if="content === 'page'" />
        <FileTabPage v-else-if="content === 'file'" />
        <div v-else class="min-h-0 flex-1 overflow-y-auto">
          <p
            v-if="conversationGone && content === 'empty'"
            role="status"
            class="px-6 pt-6 text-center text-[13.5px] text-muted"
            data-test="conversation-gone"
          >
            {{ texts.conversationGone }}
          </p>
          <EmptyState v-if="content === 'empty'" />
          <p v-else-if="content === 'loading'" class="p-6 text-[13.5px] text-muted" data-test="content-loading">
            {{ texts.loading }}
          </p>
          <p v-else-if="content === 'link-gone'" class="p-6 text-[13.5px] text-muted" data-test="link-gone">
            {{ texts.linkGone }}
          </p>
          <RouterView v-else />
        </div>
      </div>
    </main>
    <RightPanel />

    <!-- A new one for another machine (PRD-33). -->
    <AgentSettings v-if="ui.dialog === 'agentSettings'" :key="ui.machine" @close="closeDialog()" />
    <NewConversation
      v-else-if="ui.dialog === 'newConversation'"
      :key="ui.machine"
      :preset="ui.preset"
      @close="closeDialog()"
    />
    <PasskeyPrompt v-else-if="ui.dialog === 'passkeyPrompt'" @close="closeDialog()" />
    <Devices v-else-if="ui.dialog === 'devices'" @close="closeDialog()" />
    <Machines v-else-if="ui.dialog === 'machines'" @close="closeDialog()" />
    <CloseQuestion />
    <Tooltip />
  </div>
  <main v-else class="mx-auto max-w-xl px-6 py-10">
    <p class="mb-8 text-sm font-semibold tracking-wide text-muted uppercase">
      {{ texts.appName }}
    </p>
    <p v-if="session.phase === 'loading'" data-test="loading">{{ texts.loading }}</p>
    <div v-else-if="session.phase === 'unreachable'" data-test="unreachable">
      <p>{{ texts.unreachable }}</p>
      <Btn class="mt-4" @click="loadState()">{{ texts.retry }}</Btn>
    </div>
    <div v-else-if="session.phase === 'proxySignIn'" data-test="proxy-sign-in">
      <p>{{ texts.proxySignIn }}</p>
      <Btn class="mt-4" @click="reloadForProxy()">{{ texts.reload }}</Btn>
    </div>
    <p v-else-if="session.phase === 'mismatch'" data-test="mismatch">{{ texts.mismatch }}</p>
    <RouterView v-else />
  </main>
  <!-- Outside the workspace: it is unmounted while locked, and these must stay. -->
  <LocalUpdating v-if="localUpdateState.waiting" />
  <Toast />
</template>
