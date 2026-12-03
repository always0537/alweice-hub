<script setup lang="ts">
import { useI18n } from 'vue-i18n';
import type { Status } from '../types';

// Shapes and colors: .mark-* in style.css
defineProps<{ status: Status }>();
const { t } = useI18n();
</script>

<template>
  <span :class="['mark', `mark-${status}`]" role="img" :aria-label="t(`status.${status}`)" />
</template>
