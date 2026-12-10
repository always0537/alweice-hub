<script setup lang="ts">
// Markdown from an agent. Only this component and Icon may use v-html.
import { computed, onBeforeUnmount } from 'vue'
import { md } from '../../markdown'
import { texts } from '../../texts'
import { COPY_RESET_MS, copyText } from '../../useCopy'

const props = defineProps<{ text: string; streaming?: boolean }>()
const html = computed(() => md.render(props.text))

// Each Copy code button's pending reset back to Copy code.
const resets = new Map<HTMLButtonElement, ReturnType<typeof setTimeout>>()
let gone = false
onBeforeUnmount(() => {
  gone = true
  for (const t of resets.values()) clearTimeout(t)
})

/** The Copy code buttons are part of the generated HTML, so clicks are handled here. */
async function onClick(e: MouseEvent) {
  const btn = (e.target as Element).closest<HTMLButtonElement>('[data-copy]')
  const label = btn?.querySelector('span')
  if (!btn || !label) return
  const code = btn.closest('.code-block')?.querySelector('pre')?.textContent ?? ''
  const ok = await copyText(code.replace(/\n$/, ''))
  if (gone) return
  label.textContent = ok ? texts.copied : texts.copyFailed
  btn.classList.toggle('is-copied', ok)
  clearTimeout(resets.get(btn))
  resets.set(
    btn,
    setTimeout(() => {
      resets.delete(btn)
      label.textContent = texts.copyCode
      btn.classList.remove('is-copied')
    }, COPY_RESET_MS),
  )
}
</script>

<template>
  <div :class="{ 'is-streaming': streaming }">
    <div class="md" data-find @click="onClick" v-html="html" />
  </div>
</template>
