// Text for sign-in lockouts.
import type {Lockout, UnlockTarget} from '../api';
import {translate, type TranslateFn} from '../i18n';

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;

/** How long a lockout that ends at `until` still lasts, e.g. "for 4 more minutes". */
export function remaining(until: number, now = Date.now(), t: TranslateFn = translate): string {
  const left = until - now;
  if (left < MINUTE_MS) return t('users.lockouts.lessThanMinute');
  if (left < HOUR_MS) {
    const minutes = Math.ceil(left / MINUTE_MS);
    return minutes === 1 ? t('users.lockouts.oneMinute') : t('users.lockouts.manyMinutes', {minutes});
  }
  const hours = Math.round(left / HOUR_MS);
  return hours === 1 ? t('users.lockouts.oneHour') : t('users.lockouts.manyHours', {hours});
}

/** What is locked and for how long, under the username or address. */
export function describeLockout(lockout: Lockout, now = Date.now(), t: TranslateFn = translate): string {
  const what =
    lockout.kind === 'username' ? t('users.lockouts.kindUsername') : t('users.lockouts.kindAddress');
  return t('users.lockouts.describe', {what, remaining: remaining(lockout.until, now, t)});
}

/** What to send to end one lockout. */
export function unlockTarget(lockout: Lockout): UnlockTarget {
  return lockout.kind === 'username' ? {username: lockout.key} : {address: lockout.key};
}

/** The toast after unlocking one user from their drawer. */
// The count is not shown: with several servers that each keep their own,
// none here does not mean none anywhere.
export function unlockedUserText(username: string, t: TranslateFn = translate): string {
  return t('users.unlock.toast', {username});
}
