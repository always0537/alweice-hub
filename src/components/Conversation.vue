<script setup lang="ts">
import { computed, nextTick, onMounted, ref, useTemplateRef, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import { choiceDescription, choiceLabel, machineLabel, msgText } from '../i18n';
import type { Choice, Item, Machine, PendingAnswer, Session } from '../types';
import { useCopy } from '../useCopy';
import Btn from './Btn.vue';
import Composer from './Composer.vue';
import Icon from './Icon.vue';
import Markdown from './Markdown.vue';
import PendingCard from './PendingCard.vue';
import PlanCard from './PlanCard.vue';
import Select from './Select.vue';
import StatusPill from './StatusPill.vue';
import ToolCard from './ToolCard.vue';

const props = defineProps<{ session: Session; machine: Machine; items?: Item[]; itemsError?: string }>();
const emit = defineEmits<{ openRail: [] }>();
const { t } = useI18n();

const live = computed(() => props.session.status !== 'ended' && props.session.status !== 'error');
const error = ref('');
const busy = ref(false);

// Keep the current model selectable before the agent sends its list, or when it isn't in the list
const modelOptions = computed<Choice[]>(() => {
  const { model, models } = props.session;
  return model && !models.some((m) => m.id === model) ? [{ id: model, label: model }, ...models] : models;
});
const modeOptions = computed<Choice[]>(() =>
  props.session.modes.map((c) => ({ ...c, label: choiceLabel(c), description: choiceDescription(c) })),
);

const scrollerEl = useTemplateRef<HTMLDivElement>('scroller');
const showJumpBottom = ref(false);
const { copied: cwdCopied, copy: copyCwd } = useCopy();

async function toBottom(smooth = false) {
  await nextTick();
  scrollerEl.value?.scrollTo({ top: scrollerEl.value.scrollHeight, behavior: smooth ? 'smooth' : 'auto' });
}
onMounted(() => toBottom());
watch(
  () => [props.items?.length, props.items?.at(-1)],
  () => !showJumpBottom.value && toBottom(),
);

function onScroll() {
  const el = scrollerEl.value;
  if (!el) return;
  showJumpBottom.value = el.scrollHeight - el.scrollTop - el.clientHeight > 120;
}

async function act(fn: () => Promise<unknown>) {
  error.value = '';
  busy.value = true;
  try {
    await fn();
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    busy.value = false;
  }
}

const id = props.session.id;
const send = (text: string) => act(() => api.send(id, text)).then(() => toBottom(true));
const cancel = () => act(() => api.cancel(id));
const answer = (pendingId: string, a: PendingAnswer) => act(() => api.answer(id, pendingId, a));
const setModel = (model: string | null) => model && act(() => api.update(id, { model }));
const setMode = (mode: string | null) => mode && act(() => api.update(id, { mode }));
const resume = () => act(() => api.resume(id));

const iconBtn = 'inline-grid size-[30px] place-items-center rounded-lg border border-transparent text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg';
</script>

<template>
  <main class="flex min-h-0 min-w-0 flex-col bg-bg" :style="{ '--host': machine.color }">
    <header
      class="flex items-center gap-3.5 border-b border-line bg-surface px-5 py-3 shadow-[inset_0_3px_0_var(--host)] max-md:flex-wrap max-md:gap-x-2.5 max-md:gap-y-2 max-md:px-3 max-md:py-2.5"
    >
      <button type="button" :class="[iconBtn, 'md:hidden']" :aria-label="t('nav.openList')" @click="emit('openRail')">
        <Icon name="menu" />
      </button>
      <div class="min-w-0 flex-1">
        <h1 class="truncate text-base font-semibold text-fg">{{ session.title ?? t('session.untitled') }}</h1>
        <p class="mt-[3px] flex min-w-0 items-center gap-2 text-[12.5px] text-muted">
          <span class="host-tag shrink-0 rounded-sm px-[7px] text-xs font-medium" :data-tip="machine.address">{{ machineLabel(machine) }}</span>
          <span class="shrink-0 rounded-sm bg-sunken px-[7px] text-xs font-medium text-fg-2" :data-tip="t('conversation.openedWith', { agent: session.agentName })">
            {{ session.agentName }}
          </span>
          <button
            type="button"
            class="group -ml-1.5 inline-flex min-w-0 items-center gap-[5px] rounded-sm px-1.5 py-px transition-colors duration-100 hover:bg-sunken hover:text-fg"
            :class="cwdCopied ? 'text-idle' : 'text-muted'"
            :data-tip="t('conversation.copyPath', { path: session.cwd })"
            :aria-label="t('conversation.copyPath', { path: session.cwd })"
            @click="copyCwd(session.cwd)"
          >
            <span class="truncate font-mono text-xs">{{ session.cwd }}</span>
            <Icon
              :name="cwdCopied ? 'check' : 'copy'"
              :size="13"
              class="transition-opacity duration-100 group-hover:opacity-100 group-focus-visible:opacity-100"
              :class="cwdCopied ? 'opacity-100' : 'opacity-0'"
            />
          </button>
        </p>
      </div>
      <div class="flex shrink-0 items-center gap-2 max-md:w-full">
        <StatusPill :status="session.status" />
        <div class="w-[190px] max-md:min-w-0 max-md:flex-1">
          <Select
            :model-value="session.model"
            :options="modelOptions"
            :label="t('conversation.model')"
            :placeholder="t('conversation.defaultModel')"
            size="sm"
            :disabled="!live || modelOptions.length === 0"
            @update:model-value="setModel"
          />
        </div>
        <div class="w-[150px] max-md:min-w-0 max-md:flex-1">
          <Select
            :model-value="session.mode"
            :options="modeOptions"
            :label="t('conversation.mode')"
            :placeholder="t('conversation.mode')"
            size="sm"
            :disabled="!live || modeOptions.length === 0"
            @update:model-value="setMode"
          />
        </div>
      </div>
    </header>

    <div class="relative flex min-h-0 flex-1">
      <div ref="scroller" class="scroll-thin flex-1 overflow-y-auto" @scroll="onScroll">
        <div class="mx-auto flex max-w-[828px] flex-col gap-4 px-6 pt-[26px] pb-5 max-md:px-3.5 max-md:pt-[18px] max-md:pb-3">
          <p v-if="itemsError" class="rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13px] text-error" role="alert">
            {{ itemsError }}
          </p>
          <p v-if="!items && !itemsError" class="self-center text-[13px] text-faint">{{ t('conversation.loadingHistory', { agent: session.agentName }) }}</p>
          <p v-else-if="items && items.length === 0" class="self-center text-[13px] text-faint">
            {{ live ? t('conversation.ready', { agent: session.agentName }) : t('conversation.empty') }}
          </p>
          <template v-for="it in items" :key="it.id">
            <div v-if="it.kind === 'user'" class="max-w-[82%] self-end max-md:max-w-[92%]">
              <!-- No whitespace around the text: pre-wrap would render it -->
              <p class="rounded-[12px_12px_4px_12px] border border-line bg-surface px-3.5 py-2.5 text-[15px] leading-[1.6] whitespace-pre-wrap text-fg shadow-sm">{{ it.text }}</p>
            </div>

            <div v-else-if="it.kind === 'text'" class="text-[15px] leading-[1.7] text-fg" :class="{ 'is-streaming': it.streaming }">
              <Markdown :text="it.text" />
            </div>

            <details v-else-if="it.kind === 'thinking'" class="group text-[13.5px] text-muted">
              <summary
                class="inline-flex cursor-pointer list-none items-center gap-1.5 rounded-sm py-[3px] pr-2 pl-1 select-none hover:bg-sunken hover:text-fg [&::-webkit-details-marker]:hidden"
              >
                <Icon name="chevron" :size="14" class="transition-transform duration-150 group-open:rotate-90 motion-reduce:transition-none" />
                <span>{{ t('conversation.thinking') }}</span>
              </summary>
              <p class="mt-1.5 ml-2 border-l-2 border-line-strong pl-3 whitespace-pre-wrap text-fg-2">{{ it.text }}</p>
            </details>

            <ToolCard v-else-if="it.kind === 'tool'" :tool="it" />
            <PlanCard v-else-if="it.kind === 'plan'" :entries="it.entries" />

            <p
              v-else
              :class="
                it.tone === 'error'
                  ? 'self-stretch rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13.5px] whitespace-pre-wrap text-error'
                  : 'self-center text-center text-[12.5px] whitespace-pre-wrap text-faint'
              "
            >
              {{ msgText(it.msg) }}
            </p>
          </template>

          <p
            v-if="session.status === 'error' && session.error"
            class="self-stretch rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13.5px] whitespace-pre-wrap text-error"
          >
            {{ msgText(session.error) }}
          </p>
        </div>
      </div>

      <button
        v-if="showJumpBottom"
        type="button"
        class="absolute right-6 bottom-3.5 z-[5] inline-flex items-center gap-1.5 rounded-full border border-line-strong bg-surface px-3 py-1.5 text-[12.5px] font-medium text-fg shadow-md transition-colors duration-150 hover:border-accent hover:bg-surface-hover max-md:right-3.5 max-md:bottom-2.5"
        @click="toBottom(true)"
      >
        <Icon name="arrowDown" :size="14" />
        <span>{{ t('conversation.jumpToBottom') }}</span>
      </button>
    </div>

    <div class="px-6 pb-5 max-md:px-3 max-md:pb-3 [&>*]:mx-auto [&>*]:max-w-[780px]">
      <p v-if="error" class="mb-3 rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13px] text-error" role="alert">{{ error }}</p>
      <!-- key: a new pending request must not inherit a half-made answer -->
      <PendingCard v-if="session.pending" :key="session.pending.id" :pending="session.pending" :busy="busy" @answer="answer" />
      <div
        v-if="!live"
        class="flex items-center justify-between gap-3 rounded-xl border border-dashed border-line-strong bg-surface px-3.5 py-3 text-muted"
      >
        <span>{{ session.status === 'error' ? t('conversation.stoppedByError') : t('conversation.ended') }}</span>
        <Btn variant="primary" :disabled="busy" @click="resume">{{ t('conversation.resume') }}</Btn>
      </div>
      <Composer v-else :working="session.status === 'working'" @send="send" @cancel="cancel" />
    </div>
  </main>
</template>
