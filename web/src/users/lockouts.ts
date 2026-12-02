// Text for sign-in lockouts.
import type {Lockout, UnlockTarget} from '../api';

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;

/** How long a lockout that ends at `until` still lasts, e.g. "for 4 more minutes". */
export function remaining(until: number, now = Date.now()): string {
  const left = until - now;
  if (left < MINUTE_MS) return 'for less than a minute';
  if (left < HOUR_MS) {
    const minutes = Math.ceil(left / MINUTE_MS);
    return minutes === 1 ? 'for 1 more minute' : `for ${minutes} more minutes`;
  }
  const hours = Math.round(left / HOUR_MS);
  return hours === 1 ? 'for about 1 more hour' : `for about ${hours} more hours`;
}

/** What is locked and for how long, under the username or address. */
export function describeLockout(lockout: Lockout, now = Date.now()): string {
  const what = lockout.kind === 'username' ? 'Username' : 'Address';
  return `${what}, locked ${remaining(lockout.until, now)}`;
}

/** What to send to end one lockout. */
export function unlockTarget(lockout: Lockout): UnlockTarget {
  return lockout.kind === 'username' ? {username: lockout.key} : {address: lockout.key};
}

/** The toast after unlocking one user from their drawer. */
// The count is not shown: with several servers that each keep their own,
// none here does not mean none anywhere.
export function unlockedUserText(username: string): string {
  return `Unlocked ${username}. They can sign in again.`;
}
