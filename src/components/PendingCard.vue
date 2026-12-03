<script setup lang="ts">
import { computed, ref } from 'vue';
import { useI18n } from 'vue-i18n';
import { choiceLabel } from '../i18n';
import { toolTarget, toolVerb } from '../tools';
import type { Pending, PendingAnswer } from '../types';
import Btn from './Btn.vue';
import Markdown from './Markdown.vue';
import QuestionBlock from './QuestionBlock.vue';
import StatusMark from './StatusMark.vue';

const { pending, busy = false } = defineProps<{ pending: Pending; busy?: boolean }>();
const emit = defineEmits<{ answer: [pendingId: string, answer: PendingAnswer] }>();
const { t } = useI18n();

const eyebrow = computed(() => t(`pending.kind.${pending.kind}`));

const answers = ref<Record<string, string | null>>({});
const allAnswered = computed(() => pending.kind === 'question' && pending.questions.every((q) => !!answers.value[q.question]));

function submitQuestions() {
  if (!allAnswered.value) return;
  emit('answer', pending.id, { kind: 'question', answers: answers.value as Record<string, string> });
}

const rejecting = ref(false);
const feedback = ref('');

const title = 'mb-2.5 text-[14.5px] font-semibold text-fg';
const optionVariant = (kind: string) => (kind === 'allow_once' ? 'waiting' : kind.startsWith('reject') ? 'quiet' : 'default');
</script>

<template>
  <section class="mb-3 rounded-lg border border-l-4 border-waiting-border border-l-waiting bg-waiting-tint px-4 py-3.5" :aria-label="t('status.waiting')">
    <div class="mb-1.5 inline-flex items-center gap-[7px] text-xs font-semibold text-waiting-ink">
      <StatusMark status="waiting" />
      <span>{{ eyebrow }}</span>
    </div>

    <template v-if="pending.kind === 'permission'">
      <h3 :class="title">
        {{ toolVerb(pending.tool) }}
        <span v-if="toolTarget(pending.tool)" class="ml-1 font-mono text-[13px] font-normal break-all">{{ toolTarget(pending.tool) }}</span>
      </h3>
      <pre class="scroll-thin mb-3 max-h-48 overflow-auto rounded-sm border border-line bg-code px-[11px] py-[9px] font-mono text-[12.5px] break-all whitespace-pre-wrap text-fg">{{ pending.detail }}</pre>
      <div class="flex flex-wrap gap-2">
        <Btn
          v-for="o in pending.options"
          :key="o.id"
          :variant="optionVariant(o.kind)"
          :disabled="busy"
          @click="emit('answer', pending.id, { kind: 'permission', optionId: o.id })"
        >
          {{ choiceLabel(o) }}
        </Btn>
      </div>
    </template>

    <form v-else-if="pending.kind === 'question'" class="flex flex-col gap-4" @submit.prevent="submitQuestions">
      <QuestionBlock v-for="q in pending.questions" :key="q.question" v-model="answers[q.question]" :q="q" />
      <div class="flex flex-wrap gap-2">
        <Btn type="submit" variant="waiting" :disabled="busy || !allAnswered">{{ t('pending.submitAnswers') }}</Btn>
      </div>
    </form>

    <template v-else>
      <h3 :class="title">{{ t('pending.planTitle') }}</h3>
      <div class="scroll-thin mb-3 max-h-[260px] overflow-y-auto rounded-sm border border-line bg-surface px-3.5 py-2.5 text-sm">
        <Markdown :text="pending.plan" />
      </div>
      <form v-if="rejecting" class="flex flex-col gap-2" @submit.prevent="emit('answer', pending.id, { kind: 'plan', approve: false, feedback })">
        <label for="plan-feedback" class="text-[13px] font-medium text-fg">{{ t('pending.planFeedbackLabel') }}</label>
        <textarea
          id="plan-feedback"
          v-model="feedback"
          rows="3"
          class="rounded-lg border border-line bg-surface px-3 py-2 text-[14px] text-fg focus:border-waiting focus:outline-none"
          :placeholder="t('pending.planFeedbackPlaceholder')"
        />
        <div class="flex flex-wrap gap-2">
          <Btn type="submit" variant="waiting" :disabled="busy">{{ t('pending.reject') }}</Btn>
          <Btn variant="quiet" @click="rejecting = false">{{ t('common.cancel') }}</Btn>
        </div>
      </form>
      <div v-else class="flex flex-wrap gap-2">
        <Btn variant="waiting" :disabled="busy" @click="emit('answer', pending.id, { kind: 'plan', approve: true })">{{ t('pending.approvePlan') }}</Btn>
        <Btn variant="quiet" :disabled="busy" @click="rejecting = true">{{ t('pending.rejectWithFeedback') }}</Btn>
      </div>
    </template>
  </section>
</template>
