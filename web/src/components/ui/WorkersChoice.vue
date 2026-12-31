<script setup lang="ts">
import { useId } from 'vue'

const { keepNote } = defineProps<{
  question: string
  keep: string
  keepNote?: string
  remove: string
  disabled: boolean
}>()
const removesWorkers = defineModel<boolean>({ required: true })

const name = `workers-${useId()}`
const noteId = `${name}-note`
</script>

<template>
  <fieldset class="flex min-w-0 flex-col gap-2 text-[13.5px]" :disabled="disabled">
    <legend class="mb-2 break-words" data-test="workers-question">{{ question }}</legend>
    <label class="flex cursor-pointer items-start gap-2">
      <input
        v-model="removesWorkers"
        type="radio"
        :name="name"
        :value="false"
        class="mt-1 shrink-0 accent-accent"
        :aria-describedby="keepNote ? noteId : undefined"
        data-test="keep-workers"
      />
      <span class="flex min-w-0 flex-col">
        <span>{{ keep }}</span>
        <span v-if="keepNote" :id="noteId" class="text-[12.5px] text-muted">{{ keepNote }}</span>
      </span>
    </label>
    <label class="flex cursor-pointer items-start gap-2">
      <input
        v-model="removesWorkers"
        type="radio"
        :name="name"
        :value="true"
        class="mt-1 shrink-0 accent-accent"
        data-test="remove-workers"
      />
      <span class="min-w-0">{{ remove }}</span>
    </label>
  </fieldset>
</template>
