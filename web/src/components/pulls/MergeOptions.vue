<script setup lang="ts">
import { computed, nextTick, onMounted, useTemplateRef } from 'vue'
import { canMerge, type Choosing, type Method, methodOf, type Pull } from '../../pulls'
import { texts } from '../../texts'
import Btn from '../ui/Btn.vue'
import Icon from '../ui/Icon.vue'
import Select from '../ui/Select.vue'

const { pull, choosing, isBusy } = defineProps<{
  pull: Pull
  choosing: Choosing
  isBusy: boolean
}>()
const emit = defineEmits<{ merge: [] }>()

const FIELD = 'pull-merge-method'

const options = computed(() =>
  pull.methods.map((id) => ({ id, label: texts.mergeMethods[id] })),
)
const method = computed({
  get: () => methodOf(choosing, pull) ?? '',
  set: (id) => (choosing.method = id as Method),
})
const isBlocked = computed(() => isBusy || !canMerge(pull))

const root = useTemplateRef<HTMLElement>('root')
onMounted(async () => {
  await nextTick()
  document.getElementById(FIELD)?.focus({ preventScroll: true })
  root.value?.scrollIntoView({ block: 'nearest' })
})
</script>

<template>
  <div
    ref="root"
    class="mx-3 mb-3 flex min-w-0 flex-col gap-2 rounded-lg bg-sunken p-2.5"
    data-test="pull-merge-options"
  >
    <div class="min-w-0">
      <p :id="`${FIELD}-label`" class="mb-1 text-xs text-muted">{{ texts.mergeMethod }}</p>
      <Select
        :id="FIELD"
        v-model="method"
        :options="options"
        :labelledby="`${FIELD}-label`"
      />
    </div>
    <div class="flex min-w-0 items-center gap-2">
      <label
        v-if="pull.canDeleteBranch"
        class="flex min-w-0 cursor-pointer items-center gap-2 text-[13px] text-fg-2"
      >
        <input
          v-model="choosing.deleteBranch"
          type="checkbox"
          class="size-4 shrink-0 accent-accent"
          data-test="pull-delete-branch"
        />
        <span class="truncate">{{ texts.deleteBranch }}</span>
      </label>
      <Btn
        variant="primary"
        size="sm"
        class="ml-auto shrink-0 aria-disabled:opacity-45"
        :aria-disabled="isBlocked || undefined"
        :aria-busy="isBusy || undefined"
        data-test="pull-merge"
        @click="emit('merge')"
      >
        <span
          v-if="isBusy"
          class="mark mark-working border-current border-r-transparent"
          aria-hidden="true"
        />
        <Icon v-else name="merge" :size="14" />
        {{ texts.mergePull }}
      </Btn>
    </div>
  </div>
</template>
