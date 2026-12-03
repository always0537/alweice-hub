<script setup lang="ts">
import { computed, nextTick, onMounted, ref, useTemplateRef, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import { api } from '../api';
import { sessionTitle } from '../sessions';
import { choiceDescription, choiceLabel, msgText } from '../i18n';
import type { Choice, Item, PendingAnswer, Session } from '../types';
import Composer from './Composer.vue';
import Icon from './Icon.vue';
import Markdown from './Markdown.vue';
import PendingCard from './PendingCard.vue';
import PlanCard from './PlanCard.vue';
import StatusMark from './StatusMark.vue';
import ToolCard from './ToolCard.vue';

// tabbed: the workspace shows a tab strip above, which replaces the narrow-screen header
const props = defineProps<{ session: Session; items?: Item[]; itemsError?: string; tabbed?: boolean }>();
const emit = defineEmits<{ openRail: []; openFiles: [] }>();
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

async function toBottom(smooth = false) {
  await nextTick();
  scrollerEl.value?.scrollTo({ top: scrollerEl.value.scrollHeight, behavior: smooth ? 'smooth' : 'auto' });
}
onMounted(() => toBottom());
watch(
  () => [props.items?.length, props.items?.at(-1), props.session.status],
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
const resuming = ref(false);
async function resume() {
  resuming.value = true;
  await act(() => api.resume(id));
  resuming.value = false;
  if (!error.value && matchMedia('(min-width: 761px)').matches) {
    await nextTick();
    document.getElementById('composer-input')?.focus();
  }
}

const iconBtn = 'inline-grid size-7 place-items-center rounded-md text-muted transition-colors duration-100 hover:bg-sunken hover:text-fg';
const errorBox = 'rounded-lg border border-error-border bg-error-tint px-3.5 py-2.5 text-[13.5px] whitespace-pre-wrap text-error';
</script>

<template>
  <main class="flex min-h-0 min-w-0 flex-col bg-bg">
    <header v-if="!tabbed" class="flex h-11 shrink-0 items-center gap-1.5 border-b border-line px-1.5 md:hidden">
      <button type="button" :class="iconBtn" :aria-label="t('nav.openList')" @click="emit('openRail')">
        <Icon name="menu" />
      </button>
      <StatusMark :status="session.status" :data-tip="t(`status.${session.status}`)" />
      <h1 class="min-w-0 flex-1 truncate text-[13.5px] font-medium text-fg">{{ sessionTitle(session) }}</h1>
      <button type="button" :class="iconBtn" :aria-label="t('files.show')" @click="emit('openFiles')">
        <Icon name="files" />
      </button>
    </header>

    <div class="relative flex min-h-0 flex-1">
      <div ref="scroller" class="scroll-thin flex-1 overflow-y-auto" @scroll="onScroll">
        <div
          class="mx-auto flex max-w-[780px] flex-col gap-3 px-6 pt-6 pb-4 transition-opacity duration-200 max-md:px-3.5 max-md:pt-4 motion-reduce:transition-none"
          :class="resuming ? 'opacity-50' : ''"
          :aria-busy="resuming"
        >
          <p v-if="itemsError" :class="errorBox" role="alert">{{ itemsError }}</p>
          <p v-if="!items && !itemsError" class="self-center text-[13px] text-faint">{{ t('conversation.loadingHistory', { agent: session.agentName }) }}</p>
          <p v-else-if="items && items.length === 0" class="self-center text-[13px] text-faint">
            {{ live ? t('conversation.ready', { agent: session.agentName }) : t('conversation.empty') }}
          </p>
          <template v-for="it in items" :key="it.id">
            <div v-if="it.kind === 'user'" class="my-1 max-w-[80%] self-end max-md:max-w-[92%]">
              <!-- No whitespace around the text: pre-wrap would render it -->
              <p class="rounded-xl border border-line bg-surface px-3.5 py-2.5 text-[14px] leading-[1.6] whitespace-pre-wrap text-fg">{{ it.text }}</p>
            </div>

            <div v-else-if="it.kind === 'text'" class="text-[14px] leading-[1.7] text-fg" :class="{ 'is-streaming': it.streaming }">
              <Markdown :text="it.text" />
            </div>

            <details v-else-if="it.kind === 'thinking'" class="group text-[14px]">
              <summary
                class="inline-flex min-h-[26px] cursor-pointer list-none items-center gap-1.5 rounded-md text-faint select-none hover:text-fg [&::-webkit-details-marker]:hidden"
              >
                <span>{{ t('conversation.thinking') }}</span>
                <Icon name="chevron" :size="13" class="transition-transform duration-150 group-open:rotate-90 motion-reduce:transition-none" />
              </summary>
              <p class="mt-1 border-l-2 border-line pl-3 text-[13.5px] whitespace-pre-wrap text-muted">{{ it.text }}</p>
            </details>

            <ToolCard v-else-if="it.kind === 'tool'" :tool="it" />
            <PlanCard v-else-if="it.kind === 'plan'" :entries="it.entries" />

            <details v-else-if="it.kind === 'notice' && it.detail" class="group w-full min-w-0 text-[12.5px]">
              <summary
                class="mx-auto flex w-fit cursor-pointer list-none items-center gap-1.5 rounded-md text-faint select-none hover:text-fg [&::-webkit-details-marker]:hidden"
              >
                <span>{{ msgText(it.msg) }}</span>
                <Icon name="chevron" :size="13" class="transition-transform duration-150 group-open:rotate-90 motion-reduce:transition-none" />
              </summary>
              <div class="mt-2 max-h-96 overflow-y-auto rounded-lg border border-line bg-surface px-3.5 py-2.5 text-[13px] leading-[1.6] [overflow-wrap:anywhere] text-muted">
                <Markdown :text="it.detail" />
              </div>
            </details>

            <p
              v-else
              :class="it.tone === 'error' ? errorBox : 'self-center text-center text-[12.5px] whitespace-pre-wrap text-faint'"
            >
              {{ msgText(it.msg) }}
            </p>
          </template>

          <div v-if="session.status === 'working'" class="flex min-h-[26px] items-center gap-2 text-[14px] text-faint" aria-live="polite">
            <span class="mark mark-working" aria-hidden="true" />
            <span>{{ t('conversation.working') }}</span>
          </div>

          <p v-if="session.status === 'error' && session.error" :class="errorBox">{{ msgText(session.error) }}</p>
        </div>
      </div>

      <button
        v-if="showJumpBottom"
        type="button"
        class="absolute bottom-3 left-1/2 z-[5] inline-grid size-8 -translate-x-1/2 place-items-center rounded-full border border-line-strong bg-surface text-fg shadow-md transition-colors duration-150 hover:bg-surface-hover"
        :aria-label="t('conversation.jumpToBottom')"
        :data-tip="t('conversation.jumpToBottom')"
        @click="toBottom(true)"
      >
        <Icon name="arrowDown" :size="15" />
      </button>
    </div>

    <div class="px-6 pt-1 pb-4 max-md:px-3 max-md:pb-3 [&>*]:mx-auto [&>*]:max-w-[780px]">
      <p v-if="error" :class="[errorBox, 'mb-2.5']" role="alert">{{ error }}</p>
      <!-- key: a new pending request must not inherit a half-made answer -->
      <PendingCard v-if="session.pending" :key="session.pending.id" :pending="session.pending" :busy="busy" @answer="answer" />
      <Transition
        mode="out-in"
        enter-active-class="transition duration-200 ease-out motion-reduce:transition-none"
        enter-from-class="translate-y-1 opacity-0"
        leave-active-class="transition duration-150 ease-in motion-reduce:transition-none"
        leave-to-class="translate-y-1 opacity-0"
      >
        <div
          v-if="!live"
          key="ended"
          class="relative flex min-h-[54px] items-center justify-between gap-3 overflow-hidden rounded-xl border border-line bg-surface px-4 py-3 text-[13.5px] text-muted"
          :aria-busy="resuming"
        >
          <span
            v-if="resuming"
            class="absolute inset-x-0 top-0 h-0.5 w-2/5 animate-indeterminate bg-accent motion-reduce:hidden"
            aria-hidden="true"
          />
          <span v-if="resuming" class="flex min-w-0 items-center gap-2.5 text-fg-2" role="status">
            <span class="mark mark-working" aria-hidden="true" />
            <span class="truncate">{{ t('conversation.resuming', { agent: session.agentName }) }}</span>
          </span>
          <template v-else>
            <span>{{ session.status === 'error' ? t('conversation.stoppedByError') : t('conversation.ended') }}</span>
            <button
              type="button"
              class="inline-grid size-8 shrink-0 place-items-center rounded-full bg-fg text-bg transition-colors duration-100 enabled:hover:opacity-85 disabled:opacity-40"
              :disabled="busy"
              :aria-label="t('conversation.resume')"
              :data-tip="t('conversation.resume')"
              @click="resume"
            >
              <Icon name="play" :size="14" />
            </button>
          </template>
        </div>
        <Composer
          v-else
          key="composer"
          :working="session.status === 'working'"
          :modes="modeOptions"
          :mode="session.mode"
          :models="modelOptions"
          :model="session.model"
          @send="send"
          @cancel="cancel"
          @set-mode="setMode"
          @set-model="setModel"
        />
      </Transition>
    </div>
  </main>
</template>
