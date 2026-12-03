// Single sign-on errors: the gateway's callback sends the browser back with
// `?login_error=<code>` (see LoginError::code in crates/gateway/src/oidc).
import {translate, type MessageKey, type TranslateFn} from '../i18n';

const MESSAGE_KEYS: Record<string, MessageKey> = {
  expired: 'auth.loginError.expired',
  cancelled: 'auth.loginError.cancelled',
  unavailable: 'auth.loginError.unavailable',
  no_username: 'auth.loginError.no_username',
  disabled: 'auth.loginError.disabled',
  not_allowed: 'auth.loginError.not_allowed',
  username_taken: 'auth.loginError.username_taken',
  failed: 'auth.loginError.failed',
};

export function loginErrorMessage(code: string, t: TranslateFn = translate): string {
  return t(MESSAGE_KEYS[code] ?? 'auth.loginError.failed');
}

/**
 * Reads `login_error` from the page address and removes it, so a reload
 * does not show the error again.
 */
export function takeLoginErrorCode(): string | null {
  const params = new URLSearchParams(window.location.search);
  const code = params.get('login_error');
  if (code === null) return null;
  params.delete('login_error');
  const query = params.toString();
  const url = `${window.location.pathname}${query ? `?${query}` : ''}${window.location.hash}`;
  window.history.replaceState(null, '', url);
  return code;
}

export function takeLoginError(): string {
  const code = takeLoginErrorCode();
  return code === null ? '' : loginErrorMessage(code);
}
