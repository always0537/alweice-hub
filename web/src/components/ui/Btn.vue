<script setup lang="ts">
import { computed } from 'vue'

// variant 'waiting' is the primary button of a pending-request card (amber instead of accent)
const {
  variant = 'default',
  size = 'md',
  type = 'button',
} = defineProps<{
  variant?: 'default' | 'primary' | 'quiet' | 'waiting'
  size?: 'md' | 'sm'
  type?: 'button' | 'submit'
}>()

const variants = {
  default:
    'bg-surface border-line text-fg enabled:hover:bg-surface-hover enabled:hover:border-line-strong',
  primary:
    'bg-accent border-accent text-accent-ink enabled:hover:bg-accent-hover enabled:hover:border-accent-hover',
  quiet:
    'bg-transparent border-transparent text-muted enabled:hover:bg-surface-hover enabled:hover:border-line enabled:hover:text-fg',
  waiting:
    'bg-waiting-btn border-waiting-btn text-waiting-btn-ink enabled:hover:bg-waiting-btn-hover enabled:hover:border-waiting-btn-hover',
}

const cls = computed(() => [
  'inline-flex items-center gap-1.5 rounded-lg border font-medium whitespace-nowrap transition-colors duration-100 disabled:opacity-45',
  size === 'sm' ? 'h-[30px] px-2.5 text-[13px]' : 'h-8 px-3 text-[13.5px]',
  variants[variant],
])
</script>

<template>
  <button :type="type" :class="cls"><slot /></button>
</template>
