import { type Component, computed, nextTick, type Ref, ref, shallowRef, watch } from 'vue'
import type { MachineId } from '../api'
import type { IconName } from '../components/ui/icons'
import { texts } from '../texts'
import { ui } from '../ui'
import { detached } from '../windows/me'
import { openRightPanel, rightPanelShown } from './layout'
import type { Tab } from './tabs'

const ORDER = ['files', 'pulls', 'git'] as const
export type RightViewId = (typeof ORDER)[number]

export interface RightView {
  id: RightViewId
  icon: IconName
  label: string
  count: () => number
  countLabel: (n: number) => string
  shown: () => boolean | null
  component: Component
}

export interface ConversationRef {
  machine: MachineId
  id: string
}

const STORAGE_KEY = 'alweice-hub-right-view'

const current = ref<RightViewId>('files')
export const rightView: Readonly<Ref<RightViewId>> = current

const asked = shallowRef<ConversationRef | null>(null)
export const askedConversation: Readonly<Ref<ConversationRef | null>> = asked
export function forgetAsked(): void {
  asked.value = null
}

let drawerOpenedFor: ConversationRef | null = null
export const isDrawerFor = (tab: Tab | null): boolean =>
  tab?.kind === 'session' &&
  tab.id === drawerOpenedFor?.id &&
  tab.machine === drawerOpenedFor.machine

const registered = shallowRef<RightView[]>([])

export function addRightView(view: RightView): () => void {
  registered.value = [...registered.value.filter((v) => v.id !== view.id), view].sort(
    (a, b) => ORDER.indexOf(a.id) - ORDER.indexOf(b.id),
  )
  return () => {
    registered.value = registered.value.filter((v) => v !== view)
  }
}

export const viewOf = (id: RightViewId): RightView | undefined =>
  registered.value.find((v) => v.id === id)

export const viewsToPick = computed(() => registered.value.filter((v) => v.shown() === true))

export const isViewShown = (view: RightViewId): boolean =>
  rightPanelShown.value && current.value === view

const countsOf = (views: RightView[]): string[] =>
  views.filter((v) => v.count() > 0).map((v) => v.countLabel(v.count()))

export const nameOfView = (view: RightView): string =>
  texts.nameWithDetails(view.label, countsOf([view]))

export const sidePanelName = computed(() =>
  texts.nameWithDetails(texts.sidePanel, countsOf(viewsToPick.value)),
)

export const sidePanelCount = computed(() =>
  viewsToPick.value.reduce((sum, v) => sum + v.count(), 0),
)

function readSaved(): RightViewId {
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    return ORDER.find((id) => id === saved) ?? 'files'
  } catch {
    return 'files'
  }
}

function stopAt(view: RightViewId): void {
  current.value = view
  try {
    localStorage.setItem(STORAGE_KEY, view)
  } catch {
    // Storage throws when it is full, or not allowed (private mode).
  }
}

export function showRight(view: RightViewId, session?: ConversationRef): void {
  if (detached.value) return
  stopAt(view)
  openRightPanel()
  if (!session) return
  asked.value = session
  drawerOpenedFor = session
}

function isFocusOutsidePanel(): boolean {
  const focused = document.activeElement
  if (focused === null || focused === document.body) return false
  return focused.closest('[data-test=right-panel]') === null
}

function goBackToFiles(): void {
  const leavesFocus = isFocusOutsidePanel()
  stopAt('files')
  if (leavesFocus) return
  void nextTick(() =>
    document.querySelector<HTMLElement>('[data-test=right-view][data-view=files]')?.focus(),
  )
}

export function startRightView(): void {
  current.value = readSaved()
  watch(
    () => ui.rightDrawer,
    (isOpen) => {
      if (!isOpen) drawerOpenedFor = null
    },
    { immediate: true, flush: 'sync' },
  )
  watch(
    () => viewOf(current.value)?.shown() === false,
    (isGone) => {
      if (isGone) goBackToFiles()
    },
    { immediate: true },
  )
}
