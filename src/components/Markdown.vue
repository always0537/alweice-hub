<script lang="ts">
import MarkdownIt, { type RendererRule as RenderRule } from 'markdown-it';
import hljs from 'highlight.js/lib/common';
import { resolveRelative } from '../files';
import { i18n } from '../i18n';
import { iconSvg } from './icons';

/** Set when the markdown is a file in the conversation folder rather than agent output */
export type MarkdownFile = {
  path: string;
  imageUrl: (path: string) => string;
};

// html: false keeps agent output from becoming live markup (see v-html rules).
// breaks: true renders newlines the way a terminal does; agents write for terminals.
const chat = new MarkdownIt({ html: false, linkify: true, breaks: true });
// Files are written for a markdown viewer, where a single newline does not break the line
const doc = new MarkdownIt({ html: false, linkify: true, breaks: false });

const fence: RenderRule = (tokens, idx) => {
  const { t } = i18n.global;
  const esc = chat.utils.escapeHtml;
  const token = tokens[idx];
  const lang = token.info.trim().split(/\s+/)[0] ?? '';
  const known = lang && hljs.getLanguage(lang);
  const body = known
    ? hljs.highlight(token.content, { language: lang }).value
    : hljs.highlightAuto(token.content).value;
  return (
    `<div class="code-block"><div class="code-head"><span class="code-lang">${esc(lang || 'code')}</span>` +
    `<button type="button" class="copy-btn" data-copy aria-label="${esc(t('markdown.copyCode'))}">${iconSvg('copy')}<span>${esc(t('common.copy'))}</span></button></div>` +
    `<pre><code class="hljs">${body}</code></pre></div>`
  );
};
chat.renderer.rules.fence = fence;
doc.renderer.rules.fence = fence;

const defaultImage = doc.renderer.rules.image!;
doc.renderer.rules.image = (tokens, idx, options, env, self) => {
  const file = env as MarkdownFile;
  const token = tokens[idx];
  const target = resolveRelative(file.path, String(token.attrGet('src') ?? ''));
  if (target) token.attrSet('src', file.imageUrl(target));
  return defaultImage(tokens, idx, options, env, self);
};

const defaultLinkOpen: RenderRule = (tokens, idx, options, _env, self) => self.renderToken(tokens, idx, options);
const linkOpen = doc.renderer.rules.link_open ?? defaultLinkOpen;
doc.renderer.rules.link_open = (tokens, idx, options, env, self) => {
  const token = tokens[idx];
  const href = String(token.attrGet('href') ?? '');
  const target = resolveRelative((env as MarkdownFile).path, href);
  if (target) token.attrSet('data-file', target);
  else if (!href.startsWith('#')) {
    token.attrSet('target', '_blank');
    token.attrSet('rel', 'noopener noreferrer');
  }
  return linkOpen(tokens, idx, options, env, self);
};
</script>

<script setup lang="ts">
import { computed } from 'vue';

const props = defineProps<{ text: string; file?: MarkdownFile }>();
const emit = defineEmits<{ openFile: [path: string] }>();
const html = computed(() => (i18n.global.locale.value, props.file ? doc.render(props.text, props.file) : chat.render(props.text)));

function onClick(e: MouseEvent) {
  const el = e.target as HTMLElement;
  const link = el.closest<HTMLAnchorElement>('a[data-file]');
  if (link) {
    e.preventDefault();
    emit('openFile', link.dataset.file!);
    return;
  }
  const btn = el.closest<HTMLButtonElement>('[data-copy]');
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
