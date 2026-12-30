<script setup lang="ts">
// Under the pointer it would itself be what the rows are dragged over.
import { computed } from 'vue'
import { dropHint } from '../../files/dragging'
import { texts } from '../../texts'

const GAP = 14
const ROOM = 80

const place = computed(() => {
  if (!dropHint.value) return {}
  const { x, y } = dropHint.value
  const { innerWidth: w, innerHeight: h } = window
  return {
    ...(x + GAP + ROOM > w ? { right: `${w - x + GAP}px` } : { left: `${x + GAP}px` }),
    ...(y + GAP + ROOM > h ? { bottom: `${h - y + GAP}px` } : { top: `${y + GAP}px` }),
  }
})
</script>

<template>
  <div
    v-if="dropHint"
    class="pointer-events-none fixed z-50 rounded-md border border-line bg-surface px-2 py-1 text-[12px] text-fg shadow-md"
    :style="place"
    aria-hidden="true"
    data-test="drop-hint"
  >
    {{ dropHint.effect === 'move' ? texts.dropMove : texts.copy }}
  </div>
</template>
