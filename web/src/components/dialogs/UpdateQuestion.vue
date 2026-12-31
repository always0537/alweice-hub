<script setup lang="ts">
import { computed, onMounted, ref, useTemplateRef } from 'vue'
import { ApiError, startUpdate } from '../../api'
import { transfers } from '../../files/transfers'
import { machineOf, machinesState } from '../../machines'
import { session } from '../../session'
import { sessionsOf } from '../../sessions'
import { terminalsOf } from '../../terminals'
import { texts } from '../../texts'
import {
  confirmText,
  conversationsText,
  terminalsText,
  transfersPausedBy,
  updateErrorText,
  updatesLocal,
  type ResultText,
  type UpdatePlan,
} from '../../update'
import Btn from '../ui/Btn.vue'

const {
  plan,
  titled = false,
  start = startUpdate,
} = defineProps<{
  plan: UpdatePlan
  titled?: boolean
  start?: typeof startUpdate
}>()
const emit = defineEmits<{ cancel: []; done: [] }>()

const text = computed(() =>
  confirmText(
    machinesState,
    plan,
    (id) => machineOf(id)?.name ?? id,
    (id) => conversationsText(machineOf(id), sessionsOf(id).sessions ?? []),
    (id) => terminalsText(terminalsOf(id).terminals ?? []),
    transfersPausedBy(
      { local: updatesLocal(machinesState, plan), machines: plan.machines },
      transfers().value,
    ),
  ),
)

const busy = ref(false)
const error = ref<ResultText | null>(null)
const confirmBtn = useTemplateRef<{ $el: HTMLElement }>('confirmButton')

onMounted(() => confirmBtn.value?.$el.focus())

async function confirm() {
  if (busy.value) return
  busy.value = true
  error.value = null
  try {
    await start(plan)
    emit('done')
  } catch (e) {
    if (session.signedIn && e instanceof ApiError) error.value = updateErrorText(e.code, e.message)
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div class="flex flex-col gap-2" data-test="update-question" @keydown.esc.stop.prevent="emit('cancel')">
    <p v-if="titled" class="text-[13.5px] font-medium" data-test="update-question-title">
      {{ texts.updateConfirmTitle }}
    </p>
    <p v-if="text.localFirst" class="text-[13px]" data-test="update-local-first">
      {{ text.localFirst }}
    </p>
    <ul class="flex flex-col gap-1 text-[13px]">
      <li v-for="(line, i) in text.lines" :key="i" data-test="update-line">{{ line }}</li>
      <li v-if="text.transfers" data-test="update-transfers">{{ text.transfers }}</li>
    </ul>
    <p v-if="error" class="text-xs text-error" role="alert" data-test="update-error">
      <span>{{ error.label }}</span>
      <span v-if="error.detail" class="block whitespace-pre-line">{{ error.detail }}</span>
    </p>
    <div class="flex justify-end gap-2">
      <Btn size="sm" variant="quiet" data-test="update-cancel" @click="emit('cancel')">
        {{ texts.cancel }}
      </Btn>
      <Btn
        ref="confirmButton"
        size="sm"
        variant="primary"
        :disabled="busy"
        data-test="update-confirm"
        @click="confirm"
      >
        {{ texts.update }}
      </Btn>
    </div>
  </div>
</template>
