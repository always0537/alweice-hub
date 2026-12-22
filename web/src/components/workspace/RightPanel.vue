<script setup lang="ts">
// The files panel (PRD-37): the third column on a wide screen, as wide as its file lists
// (FilesArea) where they fit, and a drawer over the whole screen on a narrow one, with Close at its
// top. Not drawn at all while closed both ways.
import { severalPanes } from '../../files/extraPanes'
import { texts } from '../../texts'
import { setRightDrawer, ui } from '../../ui'
import { rightPanel } from '../../workspace/layout'
import FilesArea from '../files/FilesArea.vue'
import Icon from '../ui/Icon.vue'
</script>

<template>
  <aside
    v-if="rightPanel.open || ui.rightDrawer"
    :aria-label="texts.files"
    class="relative flex min-h-0 min-w-0 flex-col border-line bg-bg text-fg max-md:fixed max-md:inset-0 max-md:z-30 motion-safe:max-md:transition-[translate,visibility] motion-safe:max-md:duration-200"
    :class="[
      ui.rightDrawer ? '' : 'max-md:invisible max-md:translate-x-full',
      rightPanel.open ? '' : 'md:hidden',
      // Each of several lists has its own line on the left.
      severalPanes ? 'max-md:border-l' : 'border-l',
    ]"
    data-test="right-panel"
  >
    <div class="flex h-11 shrink-0 items-center justify-end border-b border-line px-1.5 md:hidden">
      <button
        type="button"
        class="inline-grid size-7 shrink-0 place-items-center rounded-md text-muted hover:bg-sunken hover:text-fg"
        :aria-label="texts.close"
        :data-tip="texts.close"
        data-test="right-close"
        @click="setRightDrawer(false)"
      >
        <Icon name="close" />
      </button>
    </div>
    <FilesArea />
  </aside>
</template>
