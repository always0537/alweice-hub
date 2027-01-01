<script setup lang="ts">
import { computed, ref, useId, watch } from 'vue'
import { getAutoCompactDefault, reasonOf, setAutoCompact, type Session } from '../../api'
import { thresholdOptions } from '../../autoCompact'
import { texts } from '../../texts'
import Select from '../ui/Select.vue'
import { useMachine } from './machine'

const DEFAULT = 'default'

const { session } = defineProps<{ session: Session }>()

const machine = useMachine()
const id = `auto-compact-${useId()}`

const ofMachine = ref<number | null>(null)
getAutoCompactDefault(machine.value).then(
  (threshold) => (ofMachine.value = threshold),
  () => {},
)

const own = computed(() => session.autoCompact ?? null)
const options = computed(() => [
  {
    id: DEFAULT,
    label: texts.autoCompactDefault(
      ofMachine.value === null ? '' : texts.autoCompactAt(ofMachine.value),
    ),
  },
  ...thresholdOptions(own.value),
])

const picked = ref<string | null>(null)
const error = ref('')
const shown = computed(() => picked.value ?? (own.value === null ? DEFAULT : String(own.value)))
watch(own, () => (picked.value = null))

async function pick(option: string) {
  picked.value = option
  error.value = ''
  try {
    await setAutoCompact(session.id, option === DEFAULT ? null : Number(option), machine.value)
  } catch (e) {
    picked.value = null
    error.value = reasonOf(e)
  }
}
</script>

<template>
  <div class="flex flex-col gap-1.5" data-test="auto-compact">
    <span :id="`${id}-label`" class="text-[12px] text-muted">{{ texts.autoCompact }}</span>
    <Select
      :id="id"
      :model-value="shown"
      :options="options"
      :labelledby="`${id}-label`"
      @update:model-value="pick"
    />
    <p v-if="error" class="text-[12px] break-words text-error" role="alert" data-test="auto-compact-error">
      {{ error }}
    </p>
  </div>
</template>
