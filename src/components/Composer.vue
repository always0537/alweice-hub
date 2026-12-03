<script setup lang="ts">
import { nextTick, ref, useTemplateRef, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import type { Choice } from '../types';
import Icon from './Icon.vue';
import Select from './Select.vue';

const {
  working,
  disabled = false,
  modes,
  mode,
  models,
  model,
} = defineProps<{
  working: boolean;
  disabled?: boolean;
  modes: Choice[];
  mode: string | null;
  models: Choice[];
  model: string | null;
}>();
const emit = defineEmits<{ send: [text: string]; cancel: []; setMode: [id: string | null]; setModel: [id: string | null] }>();
const { t } = useI18n();

const text = ref('');
const boxEl = useTemplateRef<HTMLTextAreaElement>('box');

watch(text, async () => {
  await nextTick();
  const el = boxEl.value;
  if (!el) return;
  el.style.height = 'auto';
  el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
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

const round = 'inline-grid size-8 shrink-0 place-items-center rounded-full transition-colors duration-100 disabled:opacity-40';
</script>

<template>
  <form
    class="rounded-xl border border-line bg-surface shadow-sm transition-colors duration-150 focus-within:border-line-strong"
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
      class="scroll-thin block max-h-[220px] min-h-14 w-full resize-none overflow-y-auto bg-transparent px-4 pt-3 pb-1 text-[14px] leading-[1.6] text-fg outline-none placeholder:text-faint"
      @keydown="onKeydown"
    />
    <div class="flex items-center gap-1 px-2 pt-1 pb-2">
      <Select
        variant="chip"
        icon="shield"
        :model-value="mode"
        :options="modes"
        :label="t('conversation.mode')"
        :placeholder="t('conversation.mode')"
        :disabled="disabled || modes.length === 0"
        @update:model-value="emit('setMode', $event)"
      />
      <div class="ml-auto flex min-w-0 items-center gap-1.5">
        <Select
          variant="chip"
          :model-value="model"
          :options="models"
          :label="t('conversation.model')"
          :placeholder="t('conversation.defaultModel')"
          :disabled="disabled || models.length === 0"
          @update:model-value="emit('setModel', $event)"
        />
        <button
          v-if="working"
          type="button"
          :class="[round, 'bg-fg text-bg hover:opacity-85']"
          :aria-label="t('composer.stop')"
          :data-tip="t('composer.stop')"
          @click="emit('cancel')"
        >
          <Icon name="stop" :size="14" />
        </button>
        <button
          v-else
          type="submit"
          :class="[round, 'bg-fg text-bg enabled:hover:opacity-85']"
          :disabled="disabled || !text.trim()"
          :aria-label="t('composer.send')"
          :data-tip="t('composer.hint')"
        >
          <Icon name="send" :size="15" />
        </button>
      </div>
    </div>
  </form>
</template>
