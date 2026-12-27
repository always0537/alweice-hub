<script setup lang="ts">
// A tab for each agent, over what that agent has beside the Hub's plugins.
import { useId, useTemplateRef } from 'vue'
import { tabAfter } from '../../tabKeys'
import { texts } from '../../texts'
import type { OutsideView } from './PluginOutside.vue'

const { views, shown, panel } = defineProps<{
  views: OutsideView[]
  /** The one of `views` that shows. */
  shown: OutsideView
  /** The id of the element it shows in. */
  panel: string
}>()
const emit = defineEmits<{ show: [agent: string] }>()

/** With how many it has, once that is known. */
const labelOf = ({ agent, outside, found }: OutsideView) =>
  texts.outsideAgent(
    agent.name,
    outside?.read?.error === null && !outside.isPartial ? found.length : null,
  )

const id = useId()
const tabId = (agent: string) => `${id}-${agent}`
const tabEls = useTemplateRef<HTMLElement[]>('tabs')
const focusTab = (agent: string) =>
  tabEls.value?.find((el) => el.id === tabId(agent))?.focus({ preventScroll: true })

function onKey(e: KeyboardEvent) {
  const to = tabAfter(e, views, shown)
  if (to === undefined) return
  emit('show', to.agent.id)
  focusTab(to.agent.id)
}

defineExpose({ focusTab })
</script>

<template>
  <div
    role="tablist"
    :aria-label="texts.agents"
    class="flex max-w-full flex-wrap gap-1 self-start rounded-lg bg-sunken p-1"
    @keydown="onKey"
  >
    <button
      v-for="one in views"
      :id="tabId(one.agent.id)"
      :key="one.agent.id"
      ref="tabs"
      type="button"
      role="tab"
      class="min-h-8 max-w-full min-w-0 cursor-pointer rounded-md px-3 py-1 text-left text-[13px] font-medium break-words focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none"
      :class="one === shown ? 'bg-surface text-fg shadow-sm' : 'text-muted hover:text-fg'"
      :aria-selected="one === shown"
      :aria-controls="panel"
      :tabindex="one === shown ? 0 : -1"
      data-test="outside-agent"
      :data-id="one.agent.id"
      @click="emit('show', one.agent.id)"
    >
      {{ labelOf(one) }}
    </button>
  </div>
</template>
