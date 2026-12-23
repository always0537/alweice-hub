<script setup lang="ts">
// The tab bar of one part of the main area on a wide screen (PRD-37, PRD-42): the part's tabs
// (scrolled sideways when they do not fit; the current one is kept in view) and All tabs. The part
// in the top left corner also has Show sidebar while the sidebar is collapsed, the one in the top
// right corner Files. A tab clicked is the current one; its × or a middle click closes it, and a tab
// dragged onto another takes that one's place. The focus on a closed tab goes to the tab current
// after it.
import { computed, nextTick, ref, useTemplateRef, watch } from 'vue'
import { isStuck } from '../../files/edit/tabEdits'
import { kindOf, sessionsOf } from '../../sessions'
import { texts } from '../../texts'
import { focusContent, focusCurrentTab, rightPanel, toggleRightPanel } from '../../workspace/layout'
import {
  closeTab,
  moveTab,
  openFile,
  openSession,
  type PartView,
  tabKey,
  tabLabel,
  tabs,
  type Tab,
} from '../../workspace/tabs'
import AgentLogo from '../ui/AgentLogo.vue'
import Icon from '../ui/Icon.vue'
import StuckDot from './StuckDot.vue'
import TabList from './TabList.vue'

const { part, active } = defineProps<{
  part: PartView
  /** The tab the part shows. */
  active: Tab | null
  /** The current part, told from the others by its color; not when there are no others. */
  marked: boolean
  showSidebar: boolean
  files: boolean
}>()
const emit = defineEmits<{ showSidebar: [] }>()

const strip = useTemplateRef<HTMLElement>('strip')
const currentKey = computed(() => (active ? tabKey(active) : null))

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
  else if (strip.value === null) focusCurrentTab()
  else (currentButton() ?? strip.value).focus()
}

// The tab being dragged; kept here, as `dataTransfer` is not there everywhere.
const dragging = ref<string | null>(null)

function onDragStart(t: Tab, e: DragEvent) {
  dragging.value = tabKey(t)
  // Firefox starts a drag only with some data set.
  e.dataTransfer?.setData('text/plain', '')
}

function onDrop(at: number) {
  if (dragging.value !== null) moveTab(dragging.value, { part: part.id, index: at })
  dragging.value = null
}
</script>

<template>
  <div
    class="flex h-9 shrink-0 items-center border-b border-line"
    :data-current-part="marked || undefined"
    data-test="tab-bar"
  >
    <button
      v-if="showSidebar"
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
        v-for="(t, i) in part.tabs"
        :key="tabKey(t)"
        class="group flex shrink-0 items-center border-r border-line"
        :class="[
          currentKey === tabKey(t) ? 'bg-bg text-fg' : 'bg-sunken text-muted',
          marked && currentKey === tabKey(t) ? 'shadow-[inset_0_2px_0_var(--accent)]' : '',
        ]"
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
      <TabList v-if="part.tabs.length > 0" variant="more" :tabs="part.tabs" :active="active" />
      <button
        v-if="files"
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
