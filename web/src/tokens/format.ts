import type {ApiToken} from '../api';
import {translate, type TranslateFn} from '../i18n';

const DAY_MS = 86_400_000;

/** How long a new token stays valid; the gateway caps it (`[api_tokens] max_lifetime_days`). */
export function getLifetimes(t: TranslateFn = translate) {
  return [
    {value: '7', label: t('tokens.lifetime.7d')},
    {value: '30', label: t('tokens.lifetime.30d')},
    {value: '90', label: t('tokens.lifetime.90d')},
    {value: '365', label: t('tokens.lifetime.365d')},
  ];
}

export const LIFETIMES = getLifetimes();

/** When a token made at `now` for `days` days expires, in Unix milliseconds. */
export function expiresAt(days: string, now = Date.now()): number {
  return now + Number(days) * DAY_MS;
}

/** The addresses and ranges typed one per line (or separated by commas or spaces). */
export function parseAllowedIps(text: string): string[] {
  return text
    .split(/[\s,]+/)
    .map(part => part.trim())
    .filter(part => part !== '');
}

export function isExpired(token: ApiToken, now = Date.now()): boolean {
  return token.expiresAt <= now;
}
