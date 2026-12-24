<script setup lang="ts">
// A plugin's description, in its author's words, which can be a page of them: two lines, and the
// rest on request.
import { nextTick, onBeforeUnmount, onMounted, ref, useId, useTemplateRef, watch } from 'vue'
import { textLines } from '../../textLines'
import { texts } from '../../texts'

const { text } = defineProps<{ text: string }>()

const LINES = 2

const id = useId()
const textEl = useTemplateRef<HTMLElement>('text')
const buttonEl = useTemplateRef<HTMLElement>('button')
const isLong = ref(false)
/** Kept when the text fits for a while, as in a window made wider. */
const isOpen = ref(false)

function measure() {
  if (textEl.value) isLong.value = textLines.isOver(textEl.value, LINES)
}
const resizes = new ResizeObserver(measure)
onMounted(() => {
  measure()
  resizes.observe(textEl.value!)
})
onBeforeUnmount(() => resizes.disconnect())
watch(() => text, measure, { flush: 'post' })

async function toggle() {
  isOpen.value = !isOpen.value
  await nextTick()
  // Closing a long text can leave the button far above what is in view.
  buttonEl.value?.scrollIntoView({ block: 'nearest' })
}
</script>

<template>
  <div class="flex min-w-0 flex-col items-start gap-0.5">
    <!-- `line-clamp-2` is LINES; the line height is set for textLines to read. -->
    <p
      :id="id"
      ref="text"
      class="max-w-full text-[13px] leading-5 break-words whitespace-pre-line text-fg-2"
      :class="isOpen ? '' : 'line-clamp-2'"
      data-test="plugin-description"
    >
      {{ text }}
    </p>
    <button
      v-if="isLong"
      ref="button"
      type="button"
      class="rounded py-0.5 text-xs font-medium text-muted hover:text-fg hover:underline"
      :aria-expanded="isOpen"
      :aria-controls="id"
      data-test="plugin-more"
      @click="toggle"
    >
      {{ isOpen ? texts.showLess : texts.showMore }}
    </button>
  </div>
</template>
