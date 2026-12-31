<script setup lang="ts">
const { count } = defineProps<{ count: number }>()
</script>

<template>
  <span
    v-if="count > 0"
    class="pointer-events-none absolute -top-0.5 -right-0.5 grid h-3.5 min-w-3.5 place-items-center rounded-full bg-accent px-1 text-[9px] leading-none font-semibold text-accent-ink"
    aria-hidden="true"
    data-test="count-badge"
    >{{ count > 99 ? '99+' : count }}</span
  >
</template>
