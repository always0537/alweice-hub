<script setup lang="ts">
import {
  computed,
  getCurrentScope,
  onBeforeUnmount,
  onMounted,
  type ShallowRef,
  shallowRef,
  watch,
} from 'vue'
import { useRoute, useRouter } from 'vue-router'
import AgentSettings from './components/dialogs/AgentSettings.vue'
import Devices from './components/dialogs/Devices.vue'
import Machines from './components/dialogs/Machines.vue'
import NewConversation from './components/dialogs/NewConversation.vue'
import PasskeyPrompt from './components/dialogs/PasskeyPrompt.vue'
import Plugins from './components/dialogs/Plugins.vue'
import ProjectPlugins from './components/dialogs/ProjectPlugins.vue'
import CloseQuestion from './components/files/CloseQuestion.vue'
import LocalUpdating from './components/LocalUpdating.vue'
import LockScreen from './components/LockScreen.vue'
import PasskeyUnlock from './components/PasskeyUnlock.vue'
import Sidebar from './components/sidebar/Sidebar.vue'
import BlockedWindows from './components/workspace/BlockedWindows.vue'
import NarrowBar from './components/workspace/NarrowBar.vue'
import PartsView from './components/workspace/PartsView.vue'
import RightPanel from './components/workspace/RightPanel.vue'
import TabMenu from './components/workspace/TabMenu.vue'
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
import { trackGone } from './gone'
import { localUpdateState } from './localUpdate'
import { lockState } from './lock'
import { connectAgain, resetNotifications } from './notifications'
import { session } from './session'
import { watchSignIn } from './sessions'
import { resetSignIns } from './signIns'
import { resetRestarts } from './restart'
import { loadState } from './state'
import { texts } from './texts'
import { closeDialog, setDrawer, setRightDrawer, ui } from './ui'
import { detached } from './windows/me'
import { reopenWindows } from './windows/restore'
import { focusContent } from './workspace/layout'
import { startSides } from './workspace/sides'
import {
  activeTab,
  setCloseGuard,
  startTabs,
  tabKey,
  tabsInView,
} from './workspace/tabs'
import { startRetarget } from './files/manage'
import { startPathLinks } from './files/pathLinks'

const router = useRouter()
const route = useRoute()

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
 * Signed in, not locked and the core answering: the sidebar and the main area. They also stay while
 * the core cannot be reached and a part on the page shows a file being edited, which says so itself
 * and can be typed into (PRD-40 decision 19).
 */
const workspace = computed(
  () =>
    (session.phase === 'ready' || (session.phase === 'unreachable' && tabsInView().some(hasText))) &&
    session.signedIn &&
    !lockState.locked &&
    route.path !== '/login',
)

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
/** The sidebar and the files panel; `null` in a detached window, until it is a main one. */
const sides: ShallowRef<ReturnType<typeof startSides> | null> = shallowRef(null)
const scope = getCurrentScope()!
watch(
  detached,
  (is) => {
    if (!is) sides.value ??= scope.run(() => startSides(router))!
  },
  { immediate: true },
)
// Of a detached window that is a main one now; those of the page loaded are fitted on mount.
watch(sides, (now) => now?.fit(null), { flush: 'post' })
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
    void reopenWindows()
    startConversationCache()
    useCommands()
      .load({ quiet: true })
      .catch(() => {})
  },
  { immediate: true },
)
// Signing out (also from the lock screen) forgets what this page knew about notifications, and the
// sign-ins to the agents' accounts and the conversations being restarted, which locking must keep.
watch(
  () => session.signedIn,
  (signedIn) => {
    if (signedIn) return
    resetNotifications()
    resetSignIns()
    resetRestarts()
  },
)
onMounted(async () => {
  sides.value?.fit(null)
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
    class="grid h-dvh grid-cols-[minmax(0,1fr)] bg-bg text-fg"
    :class="sides && 'md:grid-cols-(--rail-cols)'"
    :style="sides && { '--rail-cols': sides.columns }"
  >
    <Sidebar
      v-if="sides"
      v-model:width="sides.width"
      class="max-md:fixed max-md:inset-y-0 max-md:left-0 max-md:z-30 max-md:w-[min(300px,86vw)] max-md:shadow-drawer motion-safe:max-md:transition-[translate,visibility] motion-safe:max-md:duration-200"
      :class="[ui.drawer ? '' : 'max-md:invisible max-md:-translate-x-full', sides.collapsed ? 'md:hidden' : '']"
      @collapse="sides.collapsed = true"
    />
    <div
      v-if="sides && ui.drawer"
      class="fixed inset-0 z-[25] bg-scrim md:hidden"
      aria-hidden="true"
      data-test="scrim"
      @click="setDrawer(false)"
    />

    <main class="flex min-h-0 min-w-0 flex-col">
      <p
        v-if="eventsState.reconnecting && !localUpdateState.waiting && !tabsInView().some(saysNoHub)"
        role="status"
        class="shrink-0 border-b border-error-border bg-error-tint px-4 py-1.5 text-center text-[13px] text-error"
        data-test="reconnecting"
      >
        {{ texts.connectionLost }}
      </p>
      <BlockedWindows v-if="sides" />
      <!-- Only on a narrow screen, where the parts have no tab bars; a detached window has those,
           however narrow it is. -->
      <NarrowBar v-if="sides" />
      <PartsView
        :collapsed="sides?.collapsed ?? false"
        :detached="!sides"
        @show-sidebar="sides && (sides.collapsed = false)"
      />
    </main>
    <RightPanel v-if="sides" />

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
    <Plugins v-else-if="ui.dialog === 'plugins'" @close="closeDialog()" />
    <ProjectPlugins
      v-else-if="ui.dialog === 'projectPlugins' && ui.session !== null"
      :key="`${ui.machine}/${ui.session}`"
      :machine="ui.machine"
      :session-id="ui.session"
      @close="closeDialog()"
    />
    <CloseQuestion />
    <TabMenu />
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
