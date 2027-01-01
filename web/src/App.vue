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
import NewConversation from './components/dialogs/NewConversation.vue'
import PasskeyPrompt from './components/dialogs/PasskeyPrompt.vue'
import ProjectPlugins from './components/dialogs/ProjectPlugins.vue'
import ScheduleDialog from './components/dialogs/ScheduleDialog.vue'
import Settings from './components/dialogs/Settings.vue'
import TeamTasks from './components/dialogs/TeamTasks.vue'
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
import { followLocalUpdate, localUpdateState } from './localUpdate'
import { lockState } from './lock'
import { connectAgain, resetNotifications } from './notifications'
import { resetPulls, startPulls } from './pulls'
import { startRemoteClock } from './remoteClock'
import { resetRestarts } from './restart'
import { startSchedules } from './schedules'
import { finishSignIn, resetServices } from './services'
import { session } from './session'
import { watchSignIn } from './sessions'
import { resetSignIns } from './signIns'
import { loadState } from './state'
import { texts } from './texts'
import { leadToWaits } from './updateLead'
import { closeDialog, openSettings, setDrawer, setRightDrawer, ui } from './ui'
import { detached } from './windows/me'
import { reopenWindows } from './windows/restore'
import { focusContent } from './workspace/layout'
import './workspace/registerRightViews'
import { isDrawerFor } from './workspace/rightView'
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

function placeByState() {
  if (session.phase !== 'ready') return
  if (!session.signedIn && route.path !== '/login') router.replace('/login')
  else if (session.signedIn && route.path === '/login') router.replace('/')
}

const locked = computed(() => session.phase === 'ready' && session.signedIn && lockState.locked)

const workspace = computed(
  () =>
    (session.phase === 'ready' || (session.phase === 'unreachable' && tabsInView().some(hasText))) &&
    session.signedIn &&
    !lockState.locked &&
    route.path !== '/login',
)

trackGone(router)
startTabs(router)
setCloseGuard(mayClose)
onBeforeUnmount(() => setCloseGuard(null))
const onLeave = (e: BeforeUnloadEvent) => {
  if (losesWords()) e.preventDefault()
}
window.addEventListener('beforeunload', onLeave)
onBeforeUnmount(() => window.removeEventListener('beforeunload', onLeave))
startFileTabs()
const sides: ShallowRef<ReturnType<typeof startSides> | null> = shallowRef(null)
const scope = getCurrentScope()!
watch(
  detached,
  (is) => {
    if (!is) sides.value ??= scope.run(() => startSides(router))!
  },
  { immediate: true },
)
watch(sides, (now) => now?.fit(null), { flush: 'post' })
startPulls()
startSchedules()
startRemoteClock()
startRetarget()
startPathLinks()

watch(() => [session.phase, session.signedIn, route.path], placeByState)
watch(
  () => `${route.fullPath} ${activeTab.value ? tabKey(activeTab.value) : ''}`,
  () => {
    const fromRight = ui.rightDrawer
    setDrawer(false)
    if (isDrawerFor(activeTab.value)) return
    setRightDrawer(false)
    if (fromRight) focusContent()
  },
)
watchSignIn()
followLocalUpdate()
leadToWaits()
watch(
  () => session.signedIn && session.phase === 'ready' && !lockState.locked,
  (ready) => {
    if (!ready) return
    void startEdits()
    void connectAgain()
    void reopenWindows()
    startConversationCache()
    if (finishSignIn()) openSettings('services')
    useCommands()
      .load({ quiet: true })
      .catch(() => {})
  },
  { immediate: true },
)
watch(
  () => session.signedIn,
  (signedIn) => {
    if (signedIn) return
    closeDialog()
    resetNotifications()
    resetSignIns()
    resetServices()
    resetPulls()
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
      <NarrowBar v-if="sides" />
      <PartsView
        :collapsed="sides?.collapsed ?? false"
        :detached="!sides"
        @show-sidebar="sides && (sides.collapsed = false)"
      />
    </main>
    <RightPanel v-if="sides" />

    <Settings v-if="ui.dialog === 'settings'" @close="closeDialog()" />
    <NewConversation
      v-else-if="ui.dialog === 'newConversation'"
      :key="ui.machine"
      :preset="ui.preset"
      @close="closeDialog()"
    />
    <PasskeyPrompt v-else-if="ui.dialog === 'passkeyPrompt'" @close="closeDialog()" />
    <ProjectPlugins
      v-else-if="ui.dialog === 'projectPlugins' && ui.session !== null"
      :key="`${ui.machine}/${ui.session}`"
      :machine="ui.machine"
      :session-id="ui.session"
      @close="closeDialog()"
    />
    <ScheduleDialog
      v-else-if="ui.dialog === 'schedule' && ui.schedule !== null"
      :id="ui.schedule"
      @close="closeDialog()"
    />
    <TeamTasks />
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
  <LocalUpdating v-if="localUpdateState.waiting" />
  <Toast />
</template>
