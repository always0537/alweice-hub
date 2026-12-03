<script setup lang="ts">
import { nextTick, ref, useTemplateRef, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import Btn from './Btn.vue';
import Icon from './Icon.vue';

const { working, disabled = false } = defineProps<{ working: boolean; disabled?: boolean }>();
const emit = defineEmits<{ send: [text: string]; cancel: [] }>();
const { t } = useI18n();

const text = ref('');
const boxEl = useTemplateRef<HTMLTextAreaElement>('box');

watch(text, async () => {
  await nextTick();
  const el = boxEl.value;
  if (!el) return;
  el.style.height = 'auto';
  el.style.height = `${Math.min(el.scrollHeight, 180)}px`;
});

function send() {
  const value = text.value.trim();
  if (!value || disabled) return;
  emit('send', value);
  text.value = '';
}

function onKeydown(e: KeyboardEvent) {
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    send();
  }
}
</script>

<template>
  <form
    class="rounded-xl border border-line bg-surface shadow-[var(--sh-sm),var(--sh-md)] transition-colors duration-150 focus-within:border-[color-mix(in_srgb,var(--accent)_65%,var(--line))]"
    @submit.prevent="send"
  >
    <label class="sr-only" for="composer-input">{{ t('composer.label') }}</label>
    <textarea
      id="composer-input"
      ref="box"
      v-model="text"
      rows="2"
      :disabled="disabled"
      :placeholder="working ? t('composer.placeholderBusy') : t('composer.placeholder')"
      class="scroll-thin block max-h-[180px] min-h-14 w-full resize-none overflow-y-auto bg-transparent px-3.5 pt-3 pb-1 text-[15px] leading-[1.6] text-fg outline-none placeholder:text-faint"
      @keydown="onKeydown"
    />
    <div class="flex items-center gap-2 pt-1.5 pr-2 pb-2 pl-3.5 max-md:justify-end">
      <span class="mr-auto text-xs text-faint max-md:hidden">{{ t('composer.hint') }}</span>
      <Btn v-if="working" size="sm" @click="emit('cancel')"><Icon name="stop" />{{ t('composer.stop') }}</Btn>
      <Btn type="submit" variant="primary" size="sm" :disabled="disabled || !text.trim()"><Icon name="send" />{{ t('composer.send') }}</Btn>
    </div>
  </form>
</template>
