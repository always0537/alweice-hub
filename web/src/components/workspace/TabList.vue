<script setup lang="ts">
// Tabs in a list that drops down from a button (a disclosure, not a dialog): "⋯" (All tabs) at the
// end of a part's tab bar, with the tabs of that part, and the button with the number of tabs on the
// narrow-screen bar, with those of every part. A row goes to its tab and
// closes the list; its × or a middle click closes the tab and leaves the list open. Rows cannot be
// dragged: the order is changed on the tab bar.
import { computed, useId, useTemplateRef } from 'vue'
import { closeQuestion, isStuck } from '../../files/edit/tabEdits'
import { sessionsOf, kindOf } from '../../sessions'
import { texts } from '../../texts'
import {
  closeTab,
  openFile,
  openSession,
  tabKey,
  tabLabel,
  type Tab,
} from '../../workspace/tabs'
import { useAnchoredPopover } from '../ui/anchoredPopover'
import AgentLogo from '../ui/AgentLogo.vue'
import Icon from '../ui/Icon.vue'
import StuckDot from './StuckDot.vue'

const { variant, tabs, active } = defineProps<{
  variant: 'more' | 'count'
  tabs: readonly Tab[]
  /** The current one of them. */
  active: Tab | null
}>()

const panelId = `tab-list-${useId()}`
const buttonEl = useTemplateRef<HTMLButtonElement>('button')
const panelEl = useTemplateRef<HTMLDivElement>('panel')

/** Below the button, its right edge under the button's, inside the window. */
function placeFor(r: DOMRect): Record<string, string> {
  const width = Math.min(320, window.innerWidth - 16)
  const left = Math.max(8, Math.min(r.right - width, window.innerWidth - 8 - width))
  return {
    left: `${left}px`,
    top: `${r.bottom + 4}px`,
    width: `${width}px`,
    maxHeight: `${Math.max(120, window.innerHeight - r.bottom - 12)}px`,
  }
}

const { open, place, show, hide, onEscape, onFocusOut } = useAnchoredPopover(
  buttonEl,
  panelEl,
  placeFor,
  () => null,
  // Asked about a tab closed in here: the focus goes back to it if the tab stays.
  () => closeQuestion.value !== null,
)
const onKey = (e: KeyboardEvent) => void onEscape(e)

const label = computed(() =>
  variant === 'more' ? texts.allTabs : texts.tabCount(tabs.length),
)
const anyStuck = computed(() => tabs.some(isStuck))
const currentKey = computed(() => (active ? tabKey(active) : null))

function kindOfTab(t: Tab & { kind: 'session' }): string {
  const s = sessionsOf(t.machine).sessions?.find((x) => x.id === t.id)
  return s ? kindOf(s.agentId, t.machine) : ''
}

function pick(t: Tab) {
  hide(false)
  if (t.kind === 'session') openSession(t.machine, t.id)
  else openFile(t.machine, t.path)
}
</script>

<template>
  <button
    ref="button"
    type="button"
    class="relative inline-grid h-7 min-w-7 shrink-0 place-items-center rounded-md px-1 text-[12.5px] text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg"
    :class="[open ? 'bg-sunken text-fg' : '', variant === 'count' ? 'border border-line-strong' : '']"
    :aria-label="variant === 'count' && anyStuck ? `${label} · ${texts.editNotSaved}` : label"
    :data-tip="label"
    :aria-expanded="open"
    :aria-controls="panelId"
    :data-test="variant === 'more' ? 'all-tabs' : 'tab-count'"
    @click="open ? hide(true) : show()"
    @keydown="onKey"
  >
    <Icon v-if="variant === 'more'" name="more" />
    <template v-else>
      {{ tabs.length }}
      <span v-if="anyStuck" class="absolute -top-1 -right-1 grid" aria-hidden="true">
        <StuckDot on />
      </span>
    </template>
  </button>
  <div
    :id="panelId"
    ref="panel"
    popover="manual"
    role="list"
    tabindex="-1"
    :aria-label="texts.allTabs"
    class="scroll-thin fixed inset-auto m-0 hidden flex-col overflow-y-auto rounded-lg border border-line bg-surface py-1 text-[13px] text-fg shadow-md outline-none open:flex"
    :style="place"
    data-test="tab-list"
    @keydown="onKey"
    @focusout="onFocusOut"
  >
    <div
      v-for="t in tabs"
      :key="tabKey(t)"
      role="listitem"
      class="flex min-w-0 items-center gap-1 px-1"
    >
      <button
        type="button"
        class="flex min-w-0 flex-1 items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-surface-hover"
        :class="currentKey === tabKey(t) ? 'bg-sunken' : ''"
        :aria-current="currentKey === tabKey(t) ? 'page' : undefined"
        data-test="tab-list-item"
        @click="pick(t)"
        @mousedown.middle.prevent
        @auxclick.middle.prevent="closeTab(tabKey(t))"
      >
        <AgentLogo v-if="t.kind === 'session'" :kind="kindOfTab(t)" />
        <Icon v-else name="file" :size="14" />
        <span class="min-w-0 truncate">{{ tabLabel(t).title }}</span>
        <StuckDot v-if="t.kind === 'file'" :on="isStuck(t)" />
        <span v-if="tabLabel(t).detail" class="min-w-0 shrink-0 truncate text-faint" data-test="tab-detail">
          · {{ tabLabel(t).detail }}
        </span>
      </button>
      <button
        type="button"
        class="inline-grid size-6 shrink-0 place-items-center rounded-md text-muted hover:bg-surface-hover hover:text-fg"
        :aria-label="texts.close"
        :data-tip="texts.close"
        data-test="tab-list-close"
        @click="closeTab(tabKey(t))"
      >
        <Icon name="close" :size="12" />
      </button>
    </div>
  </div>
</template>
