<script setup lang="ts">
// Says that an agent's work is held back so that it does not spend its account's extra usage
// (PRD-58), until when, and lets it go on. `agents` are those the place is about: one, or those of
// one account on several machines, which all go on together. Nothing while none is held back, or
// once the plan has reset, also before the core says so.
import { computed, ref } from 'vue'
import { allowExtraUsage, ApiError, type MachineId } from '../../api'
import { useNow } from '../../now'
import { texts } from '../../texts'
import { formatClock, usageState } from '../../usage'
import Btn from './Btn.vue'

const props = defineProps<{ agents: readonly { machine: MachineId; agentId: string }[] }>()

const now = useNow(1000)
const held = computed(() =>
  props.agents.flatMap((agent) => {
    const paused = usageState.quotas[agent.machine]?.[agent.agentId]?.paused
    return paused && paused.until * 1000 > now.value ? [{ ...agent, ...paused }] : []
  }),
)
const text = computed(() => {
  const until = formatClock(Math.max(...held.value.map((h) => h.until)))
  return held.value.some((h) => h.spending)
    ? texts.extraUsageSpending(until)
    : texts.extraUsagePaused(until)
})

const busy = ref(false)
const error = ref('')

async function allow() {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await Promise.all(held.value.map((h) => allowExtraUsage(h.agentId, h.machine)))
  } catch (e) {
    // Unreachable and signed out are shown by the app.
    if (e instanceof ApiError) error.value = e.message
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div
    v-if="held.length > 0"
    class="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5"
    role="status"
    data-test="extra-usage"
  >
    <span class="min-w-0 break-words" data-test="extra-usage-text">{{ text }}</span>
    <Btn size="sm" :disabled="busy" data-test="extra-usage-allow" @click="allow">
      {{ texts.useExtraUsage }}
    </Btn>
    <span v-if="error" class="w-full text-error" role="alert" data-test="extra-usage-error">
      {{ error }}
    </span>
  </div>
</template>
