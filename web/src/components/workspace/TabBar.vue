<script setup lang="ts">
// The tab bar of one part of the main area on a wide screen (PRD-37, PRD-42): the part's tabs
// (scrolled sideways when they do not fit, with the mouse wheel too; the current one is kept in
// view) and All tabs. The part in the top left corner also has Show sidebar while the sidebar is
// collapsed, the one in the top right corner Files. A tab clicked is the current one; its × or a
// middle click closes it. A tab dragged onto another, of this part or another one, takes that one's
// place, and goes last anywhere else on the bar (workspace/tabDrag.ts). The focus on a closed tab
// goes to the tab current after it.
import { computed, nextTick, onBeforeUnmount, onMounted, useTemplateRef, watch } from 'vue'
import { isStuck } from '../../files/edit/tabEdits'
import { kindOf, sessionsOf } from '../../sessions'
import { scrollSideways } from '../../tabWheel'
import { texts } from '../../texts'
import { touchPrimary } from '../../touch'
import { focusContent, focusCurrentTab, rightPanel, toggleRightPanel } from '../../workspace/layout'
import {
  dragTabOut,
  dragTabOver,
  dropTab,
  dropTarget,
  endTabDrag,
  startTabDrag,
  tabMenu,
} from '../../workspace/tabDrag'
import {
  closeTab,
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

const showCurrent = () => currentButton()?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
watch(currentKey, showCurrent, { flush: 'post' })
// The bar gets narrower as its part is split. Also told once as it starts.
const resizer = new ResizeObserver(showCurrent)
onMounted(() => resizer.observe(strip.value!))
onBeforeUnmount(() => resizer.disconnect())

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

/** The place in the bar a tab dragged would take. */
const dropAt = computed(() => {
  const to = dropTarget.value
  return to?.part === part.id && 'index' in to ? to.index : undefined
})
const at = (index: number) => ({ part: part.id, index })

function openMenu(t: Tab, e: MouseEvent) {
  if (touchPrimary()) return
  e.preventDefault()
  tabMenu.value = { key: tabKey(t), x: e.clientX, y: e.clientY }
}
function onKey(t: Tab, e: KeyboardEvent) {
  if (e.key !== 'ContextMenu' && !(e.key === 'F10' && e.shiftKey)) return
  if (touchPrimary()) return
  e.preventDefault()
  const { left, bottom } = (e.currentTarget as HTMLElement).getBoundingClientRect()
  tabMenu.value = { key: tabKey(t), x: left, y: bottom }
}
</script>

<template>
  <div
    class="flex h-9 shrink-0 items-center border-b border-line"
    :class="dropAt === part.tabs.length ? 'bg-accent-tint' : ''"
    :data-current-part="marked || undefined"
    data-test="tab-bar"
    @dragover="dragTabOver($event, at(part.tabs.length))"
    @dragleave="dragTabOut($event, part.id)"
    @drop="dropTab($event, at(part.tabs.length))"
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
      @wheel="scrollSideways"
    >
      <div
        v-for="(t, i) in part.tabs"
        :key="tabKey(t)"
        class="group flex shrink-0 items-center border-r border-line"
        :class="[
          currentKey === tabKey(t) ? 'text-fg' : 'text-muted',
          dropAt === i ? 'bg-accent-tint' : currentKey === tabKey(t) ? 'bg-bg' : 'bg-sunken',
          marked && currentKey === tabKey(t) ? 'shadow-[inset_0_2px_0_var(--accent)]' : '',
        ]"
        @dragover.stop="dragTabOver($event, at(i))"
        @drop.stop="dropTab($event, at(i))"
        @contextmenu="openMenu(t, $event)"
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
          @keydown="onKey(t, $event)"
          @dragstart="startTabDrag($event, tabKey(t))"
          @dragend="endTabDrag"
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
