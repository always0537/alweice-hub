<script setup lang="ts">
import { useI18n } from 'vue-i18n';
import { useCopy } from '../useCopy';
import Icon from './Icon.vue';

const props = defineProps<{ text: string; label: string }>();
const { copied, copy } = useCopy();
const { t } = useI18n();
</script>

<template>
  <button
    type="button"
    :aria-label="props.label"
    class="inline-flex items-center gap-1 rounded-sm border border-transparent px-[7px] py-0.5 text-[11.5px] transition-colors duration-100 hover:border-line hover:bg-surface-hover hover:text-fg"
    :class="copied ? 'text-idle' : 'text-muted'"
    @click="copy(props.text)"
  >
    <Icon :name="copied ? 'check' : 'copy'" :size="12" />
    <span>{{ copied ? t('common.copied') : t('common.copy') }}</span>
  </button>
</template>
