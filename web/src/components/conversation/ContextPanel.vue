<script setup lang="ts">
import { computed, ref } from 'vue'
import { getContextParts, type ContextParts, type ContextUsage, type Session } from '../../api'
import { formatTokens, usagePercent } from '../../format'
import { texts } from '../../texts'
import AutoCompactChoice from './AutoCompactChoice.vue'
import { useMachine } from './machine'

const { usage, session } = defineProps<{ usage: ContextUsage; session: Session }>()

const machine = useMachine()
const hasAutoCompact = session.autoCompact !== undefined

const filled = ref<ContextParts | null>(null)
const reading = ref<'loading' | 'failed' | 'done'>('loading')

const total = computed(() => filled.value ?? usage)
const totalText = computed(() => {
  const { used, size } = total.value
  return texts.contextUsed(formatTokens(used), formatTokens(size), usagePercent(used, size))
})
const widthOf = (tokens: number) => `${Math.min(100, (tokens * 100) / total.value.used)}%`

async function read() {
  try {
    filled.value = await getContextParts(session.id, machine.value)
    reading.value = 'done'
  } catch {
    reading.value = 'failed'
  }
}
if (hasAutoCompact) void read()
</script>

<template>
  <div class="flex flex-col gap-3">
    <div>
      <p class="font-medium">{{ texts.context }}</p>
      <p class="text-[12px] text-muted tabular-nums" data-test="context-total">{{ totalText }}</p>
    </div>
    <template v-if="hasAutoCompact">
      <ul v-if="filled" class="flex flex-col gap-2" data-test="context-parts">
        <li v-for="part in filled.parts" :key="part.name" data-test="context-part">
          <span class="flex items-baseline justify-between gap-3 text-[12px]">
            <span class="min-w-0 break-words text-fg-2">{{ part.name }}</span>
            <span class="shrink-0 text-muted tabular-nums">{{ formatTokens(part.tokens) }}</span>
          </span>
          <span
            class="mt-1 block h-[3.5px] overflow-hidden rounded-full bg-sunken"
            aria-hidden="true"
          >
            <span
              class="block h-full rounded-full bg-accent"
              :style="{ width: widthOf(part.tokens) }"
              data-test="context-bar"
            />
          </span>
        </li>
      </ul>
      <p v-else class="text-[12px] break-words text-muted" role="status" data-test="context-note">
        {{
          reading === 'loading'
            ? texts.loading
            : reading === 'failed'
              ? texts.couldntReadContext
              : texts.contextUnknown(session.agentName)
        }}
      </p>
      <AutoCompactChoice :session="session" class="border-t border-line pt-3" />
    </template>
  </div>
</template>
