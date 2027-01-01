<script setup lang="ts">
import { computed, ref } from 'vue'
import {
  ApiError,
  getAutoCompactDefault,
  reasonOf,
  setAutoCompactDefault,
  type MachineId,
} from '../../api'
import { thresholdOptions } from '../../autoCompact'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Select from '../ui/Select.vue'

const { machine } = defineProps<{ machine: MachineId }>()

const threshold = ref<number | null>(null)
const isOutdated = ref(false)
const loadError = ref('')
const saveError = ref('')

const options = computed(() => thresholdOptions(threshold.value))

async function load() {
  loadError.value = ''
  try {
    threshold.value = await getAutoCompactDefault(machine)
  } catch (e) {
    if (e instanceof ApiError && e.status === 404) isOutdated.value = true
    else loadError.value = reasonOf(e)
  }
}
void load()

async function pick(option: string) {
  const before = threshold.value
  threshold.value = Number(option)
  saveError.value = ''
  try {
    await setAutoCompactDefault(threshold.value, machine)
  } catch (e) {
    threshold.value = before
    saveError.value = reasonOf(e)
  }
}
</script>

<template>
  <section class="rounded-xl border border-line bg-sunken p-4" data-test="auto-compact-default">
    <h3 id="auto-compact-default-label" class="text-[13px] font-semibold">
      {{ texts.autoCompact }}
    </h3>
    <p class="mt-1 mb-3 text-[13px] text-muted">{{ texts.autoCompactAbout }}</p>
    <p v-if="isOutdated" class="text-[13px]" role="status" data-test="auto-compact-outdated">
      {{ texts.autoCompactOutdated }}
    </p>
    <div v-else-if="loadError" class="flex flex-col items-start gap-2" role="alert">
      <p class="text-[13px] break-words text-error" data-test="auto-compact-load-error">
        {{ loadError }}
      </p>
      <Btn size="sm" data-test="auto-compact-retry" @click="load">{{ texts.tryAgain }}</Btn>
    </div>
    <p v-else-if="threshold === null" class="text-[13px] text-muted" role="status">
      {{ texts.loading }}
    </p>
    <template v-else>
      <Select
        id="auto-compact-default"
        :model-value="String(threshold)"
        :options="options"
        labelledby="auto-compact-default-label"
        @update:model-value="pick"
      />
      <p
        v-if="saveError"
        class="mt-1 text-xs break-words text-error"
        role="alert"
        data-test="auto-compact-save-error"
      >
        {{ saveError }}
      </p>
    </template>
  </section>
</template>
