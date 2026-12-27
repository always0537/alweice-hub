<script setup lang="ts">
// What one agent has beside the Hub's plugins. It shows once the agent has answered, whatever the
// others do.
import { computed, nextTick, onBeforeUpdate, onUpdated, useTemplateRef } from 'vue'
import { type PluginsContext, waitingButton } from '../../pluginView'
import type { FoundPlugin, HubAgent, OutsideRead } from '../../plugins'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import OutsideRow from './OutsideRow.vue'

export interface OutsideView {
  agent: HubAgent
  /** `undefined` when it cannot be asked. */
  outside: OutsideRead | undefined
  /** Those of its plugins that the search finds. */
  found: FoundPlugin[]
}

const { view, query, context } = defineProps<{
  view: OutsideView
  /** What is searched for; empty for nothing. */
  query: string
  context: PluginsContext
}>()
/** The row that had the focus is gone. */
const emit = defineEmits<{ lostFocus: [] }>()

const rows = computed(() => {
  const seen = new Map<string, number>()
  return view.found.map((found) => {
    const name = `${view.agent.id}\n${found.name}\n${found.marketplace}\n${found.project}`
    const nth = seen.get(name) ?? 0
    seen.set(name, nth + 1)
    return { key: `${name}\n${nth}`, found }
  })
})
/** Why the agent that shows could not be read; `null` when it could, or was not yet. */
const error = computed(() => view.outside?.read?.error ?? null)

// A row goes when its plugin is moved: the focus it had goes on to the tab of the agent.
const listEl = useTemplateRef<HTMLElement>('list')
let focused: Element | undefined
onBeforeUpdate(() => {
  const rows = [...(listEl.value?.children ?? [])]
  focused = rows.find((row) => row.contains(document.activeElement))
})
onUpdated(async () => {
  if (focused === undefined || focused.isConnected) return
  await nextTick()
  if (document.activeElement === document.body) emit('lostFocus')
})
</script>

<template>
  <div class="flex flex-col gap-2" data-test="outside-panel" :data-id="view.agent.id">
    <p
      v-if="!view.agent.available"
      class="text-[13px] break-words text-muted"
      data-test="outside-unavailable"
    >
      {{ texts.pluginAgentUnavailable(view.agent.name, view.agent.reason) }}
    </p>
    <template v-else>
      <div v-if="error !== null" class="flex flex-col items-start gap-2" role="alert">
        <p
          class="max-w-full text-[13px] break-words whitespace-pre-line text-error"
          data-test="outside-error"
        >
          {{ texts.couldntReadOutside(view.agent.name, error) }}
        </p>
        <Btn
          size="sm"
          :class="waitingButton"
          :aria-disabled="view.outside?.isAsking || undefined"
          data-test="outside-retry"
          @click="!view.outside?.isAsking && context.followed.readOutside(view.agent.id)"
        >
          {{ texts.tryAgain }}
        </Btn>
      </div>
      <p
        v-if="!view.outside?.read || view.outside.isPartial || (error !== null && view.outside.isAsking)"
        class="text-[13px] break-words text-muted"
        role="status"
        data-test="outside-asking"
      >
        {{ texts.askingOutside(view.agent.name) }}
      </p>
      <p
        v-else-if="error === null && rows.length === 0"
        class="text-[13px] break-words text-muted"
        role="status"
        data-test="outside-none"
      >
        {{
          view.outside.read.plugins.length === 0
            ? texts.noOutsidePlugins(view.agent.name)
            : texts.noPluginsMatch(query)
        }}
      </p>
      <ul v-if="rows.length > 0" ref="list" class="divide-y divide-line">
        <OutsideRow
          v-for="{ key, found } in rows"
          :key="key"
          :found="found"
          :agent="view.agent.id"
          :context="context"
        />
      </ul>
    </template>
  </div>
</template>
