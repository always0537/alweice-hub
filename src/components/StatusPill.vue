<script setup lang="ts">
import { useI18n } from 'vue-i18n';
import type { Status } from '../types';
import StatusMark from './StatusMark.vue';

defineProps<{ status: Status }>();
const { t } = useI18n();

const tone: Partial<Record<Status, string>> = {
  waiting: 'bg-waiting-tint border-waiting-border text-waiting-ink font-medium',
  error: 'bg-error-tint border-error-border text-error',
};
</script>

<template>
  <span
    class="inline-flex items-center gap-[7px] whitespace-nowrap rounded-full border px-2.5 py-[3px] text-[12.5px]"
    :class="tone[status] ?? 'bg-sunken border-line text-muted'"
  >
    <StatusMark :status="status" />
    {{ t(`status.${status}`) }}
  </span>
</template>
