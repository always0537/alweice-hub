import { watchEffect } from 'vue';
import { createI18n } from 'vue-i18n';
import en from './locales/en';
import zhTW from './locales/zh-TW';
import type { Msg } from './types';

export const locales = [
  { key: 'en', label: 'English' },
  { key: 'zh-TW', label: '繁體中文' },
] as const;
export type Locale = (typeof locales)[number]['key'];

const STORAGE_KEY = 'alweice-agent-hub-locale';

function initialLocale(): Locale {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (locales.some((l) => l.key === saved)) return saved as Locale;
  } catch {
    // storage unavailable
  }
  return navigator.language.startsWith('zh') ? 'zh-TW' : 'en';
}

export const i18n = createI18n({
  legacy: false,
  locale: initialLocale(),
  fallbackLocale: 'en',
  messages: { en, 'zh-TW': zhTW },
});

watchEffect(() => {
  const locale = i18n.global.locale.value;
  document.documentElement.lang = locale;
  try {
    localStorage.setItem(STORAGE_KEY, locale);
  } catch {
    // storage unavailable
  }
});

/** Translates a message from the server; an unknown key is shown as is */
export function msgText(msg: Msg): string {
  const { t, te } = i18n.global;
  return te(msg.key) ? t(msg.key, msg.params ?? {}) : msg.key;
}

/** A Choice or PermissionOption: Hub-defined ones carry a key, agent-provided ones only a label */
export function choiceLabel(c: { label: string; key?: string }): string {
  const k = c.key && `${c.key}.label`;
  return k && i18n.global.te(k) ? i18n.global.t(k) : c.label;
}

export function choiceDescription(c: { description?: string; key?: string }): string | undefined {
  const k = c.key && `${c.key}.description`;
  return k && i18n.global.te(k) ? i18n.global.t(k) : c.description;
}

export function machineLabel(m: { name: string; local?: boolean }): string {
  return m.local ? i18n.global.t('machine.local') : m.name;
}
