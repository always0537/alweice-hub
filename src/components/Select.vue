<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, useId, useTemplateRef } from 'vue';
import type { Choice } from '../types';
import Icon from './Icon.vue';
import type { IconName } from './icons';

// Native <select> lists are drawn by the OS and ignore the theme. The list is a popover so dialogs and
// scroll containers can't clip it.
const {
  options,
  label,
  disabled = false,
  placeholder = '',
  size = 'md',
  variant = 'field',
  icon,
} = defineProps<{
  options: Choice[];
  label: string;
  disabled?: boolean;
  placeholder?: string;
  size?: 'sm' | 'md';
  /** chip: borderless, sized to its text, for toolbars */
  variant?: 'field' | 'chip';
  icon?: IconName;
}>();
const model = defineModel<string | null>({ default: null });

const uid = useId();
const buttonEl = useTemplateRef<HTMLButtonElement>('button');
const listEl = useTemplateRef<HTMLUListElement>('list');
const open = ref(false);
const active = ref(0);
const place = ref<Record<string, string>>({});

const current = computed(() => options.find((o) => o.id === model.value));

function position() {
  const r = buttonEl.value!.getBoundingClientRect();
  const below = window.innerHeight - r.bottom - 8;
  const above = r.top - 8;
  const down = below >= 200 || below >= above;
  place.value = {
    left: `${Math.max(8, Math.min(r.left, window.innerWidth - 8 - Math.max(r.width, 220)))}px`,
    minWidth: `${variant === 'chip' ? Math.max(r.width, 220) : r.width}px`,
    maxHeight: `${Math.min(320, down ? below : above)}px`,
    ...(down ? { top: `${r.bottom + 4}px` } : { bottom: `${window.innerHeight - r.top + 4}px` }),
  };
}

async function show() {
  if (disabled || options.length === 0) return;
  position();
  active.value = Math.max(0, options.findIndex((o) => o.id === model.value));
  listEl.value?.showPopover();
  await nextTick();
  listEl.value?.focus();
  scrollActive();
}

function hide(refocus = true) {
  if (listEl.value?.matches(':popover-open')) listEl.value.hidePopover();
  if (refocus) buttonEl.value?.focus();
}

function pick(i: number) {
  const o = options[i];
  if (o && o.id !== model.value) model.value = o.id;
  hide();
}

function scrollActive() {
  listEl.value?.querySelector(`#${CSS.escape(`${uid}-${active.value}`)}`)?.scrollIntoView({ block: 'nearest' });
}

function onListKey(e: KeyboardEvent) {
  const last = options.length - 1;
  const moves: Record<string, number> = { ArrowDown: active.value + 1, ArrowUp: active.value - 1, Home: 0, End: last };
  if (e.key in moves) {
    e.preventDefault();
    active.value = Math.min(last, Math.max(0, moves[e.key]));
    scrollActive();
  } else if (e.key === 'Enter' || e.key === ' ') {
    e.preventDefault();
    pick(active.value);
  } else if (e.key === 'Tab') {
    hide(false);
  }
}

function onButtonKey(e: KeyboardEvent) {
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    show();
  }
}

function onScroll(e: Event) {
  if (open.value && !listEl.value?.contains(e.target as Node)) hide(false);
}
window.addEventListener('scroll', onScroll, true);
window.addEventListener('resize', onScroll);
onBeforeUnmount(() => {
  window.removeEventListener('scroll', onScroll, true);
  window.removeEventListener('resize', onScroll);
});

const btn = computed(() =>
  variant === 'chip'
    ? [
        'inline-flex h-7 max-w-full min-w-0 items-center gap-1.5 rounded-md px-2 text-[13px] text-muted transition-colors duration-100 enabled:hover:bg-surface-hover enabled:hover:text-fg disabled:cursor-default disabled:opacity-55 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent',
        open.value ? 'bg-surface-hover text-fg' : '',
      ]
    : [
        'inline-flex w-full min-w-0 items-center gap-2 rounded-lg border border-line bg-surface text-left text-fg transition-colors duration-100 enabled:hover:border-line-strong disabled:cursor-default disabled:opacity-55 focus-visible:border-accent focus-visible:outline-none',
        size === 'sm' ? 'h-[30px] pr-2 pl-2.5 text-[13px]' : 'h-8 pr-2 pl-2.5 text-[13px]',
        open.value ? 'border-accent' : '',
      ],
);
</script>

<template>
  <button
    :id="`${uid}-btn`"
    ref="button"
    type="button"
    :class="btn"
    :disabled="disabled"
    aria-haspopup="listbox"
    :aria-expanded="open"
    :aria-controls="`${uid}-list`"
    :aria-label="`${label}: ${current?.label ?? placeholder}`"
    @click="open ? hide() : show()"
    @keydown="onButtonKey"
  >
    <Icon v-if="icon" :name="icon" :size="14" class="shrink-0" />
    <slot v-if="current" name="lead" :option="current" />
    <span class="min-w-0 truncate" :class="[variant === 'chip' ? '' : 'flex-1', current || variant === 'chip' ? '' : 'text-faint']">{{ current?.label ?? placeholder }}</span>
    <Icon
      name="chevron"
      :size="variant === 'chip' ? 12 : 13"
      class="shrink-0 transition-transform duration-150 motion-reduce:transition-none"
      :class="[open ? '-rotate-90' : 'rotate-90', variant === 'chip' ? '' : 'text-muted']"
    />
  </button>
  <ul
    :id="`${uid}-list`"
    ref="list"
    popover="auto"
    role="listbox"
    tabindex="-1"
    :aria-label="label"
    :aria-activedescendant="`${uid}-${active}`"
    class="scroll-thin fixed inset-auto m-0 max-w-[min(420px,calc(100vw-16px))] overflow-y-auto rounded-lg border border-line bg-surface p-1 text-fg shadow-md outline-none"
    :style="place"
    @toggle="open = ($event as ToggleEvent).newState === 'open'"
    @keydown="onListKey"
  >
    <li
      v-for="(o, i) in options"
      :id="`${uid}-${i}`"
      :key="o.id"
      role="option"
      :aria-selected="o.id === model"
      class="flex cursor-pointer items-start gap-2 rounded-md px-2.5 py-1.5 text-[13px]"
      :class="i === active ? 'bg-surface-hover' : ''"
      @mouseenter="active = i"
      @click="pick(i)"
    >
      <span v-if="$slots.lead" class="mt-0.5 flex shrink-0"><slot name="lead" :option="o" /></span>
      <span class="min-w-0 flex-1">
        <span class="block truncate" :class="o.id === model ? 'font-medium text-accent' : ''">{{ o.label }}</span>
        <span v-if="o.description" class="block text-xs text-muted">{{ o.description }}</span>
      </span>
      <Icon v-if="o.id === model" name="check" :size="14" class="mt-0.5 shrink-0 text-accent" />
    </li>
  </ul>
</template>
