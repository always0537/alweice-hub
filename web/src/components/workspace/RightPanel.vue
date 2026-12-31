<script setup lang="ts">
import { computed } from 'vue'
import { MAIN } from '../../files/panes'
import { texts } from '../../texts'
import { setRightDrawer, ui } from '../../ui'
import { rightPanel } from '../../workspace/layout'
import {
  isViewShown,
  nameOfView,
  rightView,
  showRight,
  viewOf,
  viewsToPick,
} from '../../workspace/rightView'
import { iconButton } from '../files/iconButton'
import PaneResize from '../files/PaneResize.vue'
import Icon from '../ui/Icon.vue'
import CountBadge from './CountBadge.vue'

const files = computed(() => viewOf('files'))
const other = computed(() => viewsToPick.value.find((v) => v.id === rightView.value))
</script>

<template>
  <aside
    v-if="rightPanel.open || ui.rightDrawer"
    :aria-label="texts.sidePanel"
    class="relative flex min-h-0 min-w-0 flex-col border-l border-line bg-bg text-fg max-md:fixed max-md:inset-0 max-md:z-30 motion-safe:max-md:transition-[translate,visibility] motion-safe:max-md:duration-200"
    :class="[
      ui.rightDrawer ? '' : 'max-md:invisible max-md:translate-x-full',
      rightPanel.open ? '' : 'md:hidden',
    ]"
    data-test="right-panel"
  >
    <div class="flex h-9 shrink-0 items-center gap-1 border-b border-line px-1.5 max-md:h-11">
      <button
        v-for="view in viewsToPick"
        :key="view.id"
        type="button"
        class="relative"
        :class="iconButton(view.id === rightView ? 'open' : 'plain')"
        :aria-label="nameOfView(view)"
        :data-tip="nameOfView(view)"
        :aria-pressed="view.id === rightView"
        :data-view="view.id"
        data-test="right-view"
        @click="showRight(view.id)"
      >
        <Icon :name="view.icon" />
        <CountBadge :count="view.count()" />
      </button>
      <button
        type="button"
        class="ml-auto inline-grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg md:hidden"
        :aria-label="texts.close"
        :data-tip="texts.close"
        data-test="right-close"
        @click="setRightDrawer(false)"
      >
        <Icon name="close" />
      </button>
    </div>
    <component :is="files.component" v-if="files" v-show="rightView === 'files'" />
    <template v-if="rightView !== 'files' && isViewShown(rightView)">
      <component :is="other.component" v-if="other" />
      <p v-else class="p-3 text-[13px] text-muted" role="status" data-test="right-view-loading">
        {{ texts.loading }}
      </p>
      <PaneResize :pane="MAIN" alone />
    </template>
  </aside>
</template>
