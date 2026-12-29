<script setup lang="ts">
// The question before something of a variable is deleted, with the focus on Cancel.
import { onMounted, useId, useTemplateRef } from 'vue'
import { waitingButton } from '../../pluginView'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'

const { text, busy } = defineProps<{ text: string; busy: boolean }>()
const emit = defineEmits<{ cancel: []; confirm: [] }>()

const id = useId()
const rootEl = useTemplateRef<HTMLElement>('root')
const cancelEl = useTemplateRef<InstanceType<typeof Btn>>('cancel')
onMounted(() => {
  rootEl.value?.scrollIntoView({ block: 'nearest' })
  ;(cancelEl.value?.$el as HTMLElement | undefined)?.focus()
})
</script>

<template>
  <div
    ref="root"
    role="group"
    :aria-labelledby="id"
    class="flex min-w-0 flex-col gap-2 rounded-lg border border-error-border bg-error-tint px-3 py-2.5"
    data-test="variable-delete-confirm"
  >
    <p :id="id" data-test="variable-delete-text">{{ text }}</p>
    <div class="flex justify-end gap-2">
      <Btn
        ref="cancel"
        size="sm"
        variant="quiet"
        data-test="variable-delete-cancel"
        @click="emit('cancel')"
      >
        {{ texts.cancel }}
      </Btn>
      <Btn
        size="sm"
        :class="waitingButton"
        :aria-disabled="busy || undefined"
        data-test="variable-delete-go"
        @click="emit('confirm')"
      >
        {{ texts.deleteVariable }}
      </Btn>
    </div>
  </div>
</template>
