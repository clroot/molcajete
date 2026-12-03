// How users without a password here can sign in.
import type {AuthProviders} from '../api';
import {translate, type TranslateFn} from '../i18n';

export type ElsewhereKind = 'both' | 'oidc' | 'ldap';

export function signInElsewhereKind(providers: AuthProviders): ElsewhereKind | null {
  if (providers.oidc !== null && providers.ldap) return 'both';
  if (providers.oidc !== null) return 'oidc';
  if (providers.ldap) return 'ldap';
  return null;
}

/** How users without a password here sign in, in words; null when they cannot. */
export function signInElsewhere(providers: AuthProviders, t: TranslateFn = translate): string | null {
  const kind = signInElsewhereKind(providers);
  if (kind === null) return null;
  return t(`users.elsewhere.${kind}`);
}
