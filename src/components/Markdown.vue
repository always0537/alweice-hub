<script lang="ts">
import MarkdownIt from 'markdown-it';
import hljs from 'highlight.js/lib/common';
import { i18n } from '../i18n';
import { iconSvg } from './icons';

// html: false keeps agent output from becoming live markup (see v-html rules).
// breaks: true renders newlines the way a terminal does; agents write for terminals.
const md = new MarkdownIt({ html: false, linkify: true, breaks: true });

md.renderer.rules.fence = (tokens, idx) => {
  const { t } = i18n.global;
  const token = tokens[idx];
  const lang = token.info.trim().split(/\s+/)[0] ?? '';
  const known = lang && hljs.getLanguage(lang);
  const body = known
    ? hljs.highlight(token.content, { language: lang }).value
    : hljs.highlightAuto(token.content).value;
  const label = md.utils.escapeHtml(lang || 'code');
  return (
    `<div class="code-block"><div class="code-head"><span class="code-lang">${label}</span>` +
    `<button type="button" class="copy-btn" data-copy aria-label="${md.utils.escapeHtml(t('markdown.copyCode'))}">${iconSvg('copy')}<span>${md.utils.escapeHtml(t('common.copy'))}</span></button></div>` +
    `<pre><code class="hljs">${body}</code></pre></div>`
  );
};
</script>

<script setup lang="ts">
import { computed } from 'vue';

const props = defineProps<{ text: string }>();
const html = computed(() => (i18n.global.locale.value, md.render(props.text)));

function onClick(e: MouseEvent) {
  const btn = (e.target as HTMLElement).closest<HTMLButtonElement>('[data-copy]');
  if (!btn) return;
  const code = btn.closest('.code-block')?.querySelector('pre')?.textContent ?? '';
  navigator.clipboard?.writeText(code.replace(/\n$/, '')).catch(() => {});
  const label = btn.querySelector('span');
  btn.classList.add('is-copied');
  if (label) label.textContent = i18n.global.t('common.copied');
  window.setTimeout(() => {
    btn.classList.remove('is-copied');
    if (label) label.textContent = i18n.global.t('common.copy');
  }, 1500);
}
</script>

<template>
  <div class="md" @click="onClick" v-html="html" />
</template>
