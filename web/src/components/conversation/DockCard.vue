<script setup lang="ts">
// The frame of a card above the composer (the Tasks card, the background card): a rounded card
// whose title row is an icon, the title (the `title` slot, cut to one line) and a button that
// opens and closes it; open, the list (the default slot) below a line. Whether it is open is
// `v-model:open`, closed unless told. The test ids come from `testId`: the card, `-title` and
// `-toggle`.
import { computed } from 'vue'
import type { IconName } from '../ui/icons'
import Icon from '../ui/Icon.vue'

const props = defineProps<{
  testId: string
  icon: IconName
  showLabel: string
  hideLabel: string
}>()
const open = defineModel<boolean>('open', { default: false })

const label = computed(() => (open.value ? props.hideLabel : props.showLabel))
</script>

<template>
  <div class="mb-2 rounded-xl border border-line bg-surface shadow-sm" :data-test="testId">
    <div class="flex min-h-9 items-center gap-2 pr-1.5 pl-3">
      <Icon :name="icon" :size="15" class="shrink-0 text-faint" />
      <span class="min-w-0 flex-1 truncate text-[13.5px] text-fg-2" :data-test="`${testId}-title`"
        ><slot name="title"
      /></span>
      <button
        type="button"
        class="inline-grid size-7 shrink-0 place-items-center rounded-md text-faint transition-colors duration-100 hover:bg-sunken hover:text-fg focus-visible:ring-2 focus-visible:ring-accent focus-visible:outline-none motion-reduce:transition-none"
        :aria-label="label"
        :data-tip="label"
        :aria-expanded="open"
        :data-test="`${testId}-toggle`"
        @click="open = !open"
      >
        <Icon
          name="chevron"
          :size="13"
          class="transition-transform duration-150 motion-reduce:transition-none"
          :class="open ? 'rotate-90' : '-rotate-90'"
        />
      </button>
    </div>
    <div v-if="open" class="border-t border-line">
      <slot />
    </div>
  </div>
</template>
