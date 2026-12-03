import {useMemo, useSyncExternalStore} from 'react';
import {en, type MessageKey} from './locales/en';
import {ko} from './locales/ko';

export type {MessageKey} from './locales/en';

export type Locale = 'en' | 'ko';

export type LocaleInfo = {
  code: Locale;
  astryxLocale: string;
  nativeName: string;
};

export const SUPPORTED_LOCALES: readonly LocaleInfo[] = [
  {code: 'en', astryxLocale: 'en', nativeName: 'English'},
  {code: 'ko', astryxLocale: 'ko-KR', nativeName: '한국어'},
];

export const LOCALE_STORAGE_KEY = 'molcajete.locale';

const CATALOGS: Record<Locale, Record<MessageKey, string>> = {en, ko};

export type TranslateParams = Record<string, string | number>;
export type TranslateFn = (key: MessageKey, params?: TranslateParams) => string;

export function isLocale(value: unknown): value is Locale {
  return value === 'en' || value === 'ko';
}

export function getLocaleInfo(locale: Locale): LocaleInfo {
  return SUPPORTED_LOCALES.find(item => item.code === locale) ?? SUPPORTED_LOCALES[0];
}

function browserLanguages(): readonly string[] {
  if (typeof navigator === 'undefined') return [];
  if (Array.isArray(navigator.languages) && navigator.languages.length > 0) return navigator.languages;
  return navigator.language ? [navigator.language] : [];
}

/** Picks the best supported locale from BCP 47 language tags, falling back to `en`. */
export function detectLocale(languages: readonly string[] = browserLanguages()): Locale {
  for (const tag of languages) {
    const normalized = tag.trim().toLowerCase();
    if (normalized === 'ko' || normalized.startsWith('ko-')) return 'ko';
    if (normalized === 'en' || normalized.startsWith('en-')) return 'en';
  }
  return 'en';
}

function readStoredLocale(): Locale | null {
  try {
    if (typeof localStorage === 'undefined') return null;
    const stored = localStorage.getItem(LOCALE_STORAGE_KEY);
    return isLocale(stored) ? stored : null;
  } catch {
    return null;
  }
}

export function resolveInitialLocale(): Locale {
  return readStoredLocale() ?? detectLocale();
}

let currentLocale: Locale = resolveInitialLocale();
const listeners = new Set<() => void>();

export function getLocale(): Locale {
  return currentLocale;
}

function syncDocumentLang(locale: Locale): void {
  if (typeof document !== 'undefined' && document.documentElement) {
    document.documentElement.lang = locale;
  }
}

export function setLocale(locale: Locale): void {
  try {
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem(LOCALE_STORAGE_KEY, locale);
    }
  } catch {
    // Storage can be blocked in private windows or restricted contexts.
  }
  syncDocumentLang(locale);
  if (currentLocale === locale) return;
  currentLocale = locale;
  for (const listener of listeners) listener();
}

export function subscribeLocale(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Resets in-memory locale state for unit tests without touching localStorage. */
export function resetLocaleForTests(locale: Locale = 'en'): void {
  if (currentLocale === locale) return;
  currentLocale = locale;
  for (const listener of listeners) listener();
}

export function formatMessage(template: string, params?: TranslateParams): string {
  if (!params) return template;
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name: string) =>
    Object.prototype.hasOwnProperty.call(params, name) ? String(params[name]) : match,
  );
}

export function createTranslator(locale: Locale): TranslateFn {
  const catalog = CATALOGS[locale];
  return (key, params) => formatMessage(catalog[key] ?? en[key], params);
}

export function translate(key: MessageKey, params?: TranslateParams, locale: Locale = currentLocale): string {
  const catalog = CATALOGS[locale];
  return formatMessage(catalog[key] ?? en[key], params);
}

export function useLocale(): Locale {
  return useSyncExternalStore(subscribeLocale, getLocale, () => 'en');
}

export function useT(): TranslateFn {
  const locale = useLocale();
  return useMemo(() => createTranslator(locale), [locale]);
}

export function useI18n(): {locale: Locale; setLocale: (locale: Locale) => void; t: TranslateFn} {
  const locale = useLocale();
  const t = useMemo(() => createTranslator(locale), [locale]);
  return {locale, setLocale, t};
}
