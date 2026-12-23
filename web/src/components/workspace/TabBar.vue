<script setup lang="ts">
// The tab bar above the main area on a wide screen (PRD-37): Show sidebar while the sidebar is
// collapsed, the tabs (scrolled sideways when they do not fit; the current one is kept in view),
// All tabs and Files. A tab clicked is the current one; its × or a middle click closes it, and a
// tab dragged onto another takes that one's place. The focus on a closed tab goes to the tab
// current after it.
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue'
import { isStuck } from '../../files/edit/tabEdits'
import { kindOf, sessionsOf } from '../../sessions'
import { texts } from '../../texts'
import { focusContent, rightPanel, toggleRightPanel } from '../../workspace/layout'
import {
  activeTab,
  closeTab,
  currentPart,
  moveTab,
  openFile,
  openSession,
  tabKey,
  tabLabel,
  tabs,
  type Tab,
} from '../../workspace/tabs'
import AgentLogo from '../ui/AgentLogo.vue'
import Icon from '../ui/Icon.vue'
import StuckDot from './StuckDot.vue'
import TabList from './TabList.vue'

/** `detached`: in a window with nothing beside its tabs, which has no other bar when narrow. */
defineProps<{ collapsed: boolean; detached?: boolean }>()
const emit = defineEmits<{ showSidebar: [] }>()

const strip = useTemplateRef<HTMLElement>('strip')
const currentKey = computed(() => (activeTab.value ? tabKey(activeTab.value) : null))

function currentButton(): HTMLElement | null {
  return strip.value?.querySelector<HTMLElement>('[data-test=tab][aria-current=page]') ?? null
}

watch(
  currentKey,
  () => currentButton()?.scrollIntoView({ block: 'nearest', inline: 'nearest' }),
  { flush: 'post' },
)

function kindOfTab(t: Tab & { kind: 'session' }): string {
  const s = sessionsOf(t.machine).sessions?.find((x) => x.id === t.id)
  return s ? kindOf(s.agentId, t.machine) : ''
}

function go(t: Tab) {
  if (t.kind === 'session') openSession(t.machine, t.id)
  else openFile(t.machine, t.path)
}

// Where the focus waits on the strip for a tab to be the current one.
watch(currentKey, () => {
  if (document.activeElement !== strip.value) return
  void nextTick(() => currentButton()?.focus())
})

async function close(t: Tab, e: Event) {
  const item = (e.currentTarget as HTMLElement).parentElement
  const hadFocus = item?.contains(document.activeElement) ?? false
  if (!(await closeTab(tabKey(t))) || !hadFocus) return
  await nextTick()
  // It went with the tab, unless the user put it elsewhere while the tab was being saved.
  if (document.activeElement !== document.body) return
  if (tabs.value.length === 0) focusContent()
  else (currentButton() ?? strip.value)?.focus()
}

// The tab being dragged; kept here, as `dataTransfer` is not there everywhere.
const dragging = ref<string | null>(null)

function onDragStart(t: Tab, e: DragEvent) {
  dragging.value = tabKey(t)
  // Firefox starts a drag only with some data set.
  e.dataTransfer?.setData('text/plain', '')
}

function onDrop(at: number) {
  if (dragging.value !== null) moveTab(dragging.value, { part: currentPart.value, index: at })
  dragging.value = null
}
</script>

<template>
  <div
    class="flex h-9 shrink-0 items-center border-b border-line"
    :class="detached ? '' : 'max-md:hidden'"
    data-test="tab-bar"
  >
    <button
      v-if="collapsed && !detached"
      type="button"
      class="mx-1 inline-grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg"
      :aria-label="texts.showSidebar"
      :data-tip="texts.showSidebar"
      data-test="show-sidebar"
      @click="emit('showSidebar')"
    >
      <Icon name="sidebar" />
    </button>
    <div
      ref="strip"
      class="scroll-thin flex h-full min-w-0 flex-1 items-stretch overflow-x-auto overflow-y-hidden"
      tabindex="-1"
      data-test="tab-strip"
    >
      <div
        v-for="(t, i) in tabs"
        :key="tabKey(t)"
        class="group flex shrink-0 items-center border-r border-line"
        :class="currentKey === tabKey(t) ? 'bg-bg text-fg' : 'bg-sunken text-muted'"
        @dragover.prevent
        @drop.prevent="onDrop(i)"
      >
        <button
          type="button"
          draggable="true"
          class="flex h-full max-w-[240px] min-w-0 items-center gap-1.5 pr-1 pl-3 text-[12.5px] hover:text-fg"
          :aria-current="currentKey === tabKey(t) ? 'page' : undefined"
          :data-tip="t.kind === 'file' ? t.path : undefined"
          :data-key="tabKey(t)"
          data-test="tab"
          @click="go(t)"
          @mousedown.middle.prevent
          @auxclick.middle.prevent="close(t, $event)"
          @dragstart="onDragStart(t, $event)"
          @dragend="dragging = null"
        >
          <AgentLogo v-if="t.kind === 'session'" :kind="kindOfTab(t)" />
          <Icon v-else name="file" :size="14" />
          <span class="min-w-0 truncate" data-test="tab-title">{{ tabLabel(t).title }}</span>
          <StuckDot v-if="t.kind === 'file'" :on="isStuck(t)" />
          <span v-if="tabLabel(t).detail" class="shrink-0 text-faint" data-test="tab-detail">
            · {{ tabLabel(t).detail }}
          </span>
        </button>
        <button
          type="button"
          class="mr-1 inline-grid size-5 shrink-0 place-items-center rounded text-muted hover:bg-surface-hover hover:text-fg"
          :aria-label="texts.close"
          :data-tip="texts.close"
          data-test="tab-close"
          @click="close(t, $event)"
        >
          <Icon name="close" :size="12" />
        </button>
      </div>
    </div>
    <div class="flex shrink-0 items-center gap-0.5 px-1">
      <TabList v-if="tabs.length > 0" variant="more" />
      <button
        v-if="!detached"
        type="button"
        class="inline-grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg"
        :class="rightPanel.open ? 'bg-sunken text-fg' : ''"
        :aria-label="texts.files"
        :data-tip="texts.files"
        :aria-pressed="rightPanel.open"
        data-test="files-button"
        @click="toggleRightPanel()"
      >
        <Icon name="files" />
      </button>
    </div>
  </div>
</template>
