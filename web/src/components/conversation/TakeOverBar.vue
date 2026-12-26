<script setup lang="ts">
// The bar under a conversation that runs but is another Hub's (PRD-57), in the composer's place as
// the ended bar is: whose it is, the details button (it can be ended from here all the same) and
// Take over, with why that failed. The view does the taking over.
import { useTemplateRef } from 'vue'
import type { Session } from '../../api'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import MoreMenu from './MoreMenu.vue'

const props = defineProps<{
  session: Session
  ending: boolean
  endError: string
  takingOver: boolean
  takeOverError: string
}>()
const emit = defineEmits<{ takeOver: []; end: [] }>()
const button = useTemplateRef('button')
defineExpose({ focus: () => (button.value?.$el as HTMLElement | undefined)?.focus() })
</script>

<template>
  <div
    class="flex flex-col gap-2 rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-muted"
    :aria-busy="props.takingOver"
    data-test="started-elsewhere"
  >
    <div class="flex min-h-[30px] items-center justify-between gap-3">
      <span class="min-w-0">{{ texts.startedElsewhere }}</span>
      <span class="flex shrink-0 items-center gap-1.5">
        <MoreMenu
          :session="props.session"
          can-end
          :ending="props.ending"
          :end-error="props.endError"
          @end="emit('end')"
        />
        <Btn
          ref="button"
          variant="primary"
          size="sm"
          :disabled="props.takingOver"
          data-test="take-over"
          @click="emit('takeOver')"
        >
          {{ texts.takeOver }}
        </Btn>
      </span>
    </div>
    <p
      v-if="props.takeOverError"
      class="text-[13px] break-words text-error"
      role="alert"
      data-test="take-over-error"
    >
      {{ props.takeOverError }}
    </p>
  </div>
</template>
