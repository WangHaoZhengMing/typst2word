import { derived, writable } from 'svelte/store';
import cn from './locales/zh-CN.json';
import tw from './locales/zh-TW.json';
import en from './locales/en.json';
import de from './locales/de.json';
import ja from './locales/ja.json';
import es from './locales/es.json';
import ko from './locales/ko.json';
import fr from './locales/fr.json';

export const languages = {
  'zh-CN': '简体中文', 'zh-TW': '繁體中文', en: 'English', de: 'Deutsch',
  ja: '日本語', es: 'Español', ko: '한국어', fr: 'Français',
};
type Locale = keyof typeof languages;
type Key = keyof typeof cn;
const messages: Record<Locale, typeof cn> = { 'zh-CN': cn, 'zh-TW': tw, en, de, ja, es, ko, fr };
const storageKey = 'typst2word-lang';

function resolve(value: string | null): Locale | undefined {
  if (!value) return;
  const tag = value.toLowerCase().replaceAll('_', '-');
  const base = tag.split('-')[0];
  if (base === 'zh') return /-(hant|tw|mo|hk)\b/.test(tag) ? 'zh-TW' : 'zh-CN';
  if (base === 'jp') return 'ja';
  if (base === 'eng') return 'en';
  if (Object.hasOwn(languages, base)) return base as Locale;
}

function initialLocale(): Locale {
  const requested = resolve(new URLSearchParams(location.search).get('lang'));
  if (requested) return requested;
  try {
    const saved = resolve(localStorage.getItem(storageKey));
    if (saved) return saved;
  } catch { /* Storage can be disabled. */ }
  return navigator.languages.map(resolve).find(Boolean) ?? resolve(navigator.language) ?? 'en';
}

export const locale = writable<Locale>(initialLocale());
export function setLocale(value: string) {
  const lang = resolve(value);
  if (!lang) return;
  locale.set(lang);
  try { localStorage.setItem(storageKey, lang); } catch { /* Session only. */ }
  const url = new URL(location.href);
  if (url.searchParams.has('lang')) {
    url.searchParams.set('lang', lang);
    history.replaceState(history.state, '', url);
  }
}
locale.subscribe(lang => {
  document.documentElement.lang = lang;
  document.title = messages[lang].title + ' | typst2word';
  document.querySelector('meta[name="description"]')?.setAttribute('content', messages[lang].intro);
});

export const t = derived(locale, lang => (key: Key, ...args: (string | number)[]) =>
  messages[lang][key].replace(/\{(\d+)\}/g, (_, n) => String(args[n] ?? '')));

// Keep compiler diagnostics and user content intact. Only translate known exporter messages.
export const reportText = derived([locale, t], ([lang, tr]) => (text: string) => {
  if (lang === 'zh-CN') return text;
  const embedded = text.match(/^已(?:完整)?嵌入 (\d+) 个字体（约 (\d+) KB/);
  if (embedded) return tr('embedded', embedded[1], embedded[2]) + (text.includes('子集') ? ' · ' + tr('subset') : ' · ' + tr('full'));
  if (text === cn.frame) return tr('frame');
  if (text === cn.marker) return tr('marker');
  if (text === cn.staticToc) return tr('staticToc');
  if (text.startsWith('为保留分组表头或重复表尾')) return tr('split');
  const fallback = text.match(/^字体回退：当前字体 \[(.*?)\].*?回退为 "(.*?)"/);
  if (fallback) return tr('fallback') + ' · ' + fallback[1] + ' → ' + fallback[2];
  const missing = text.match(/^系统未安装字体 "(.+?)"/);
  if (missing) return tr('fallback') + ' · ' + missing[1];
  return text;
});
