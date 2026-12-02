// How users without a password here can sign in.
import type {AuthProviders} from '../api';

/** How users without a password here sign in, in words; null when they cannot. */
export function signInElsewhere(providers: AuthProviders): string | null {
  if (providers.oidc !== null && providers.ldap) return 'single sign-on or the directory';
  if (providers.oidc !== null) return 'single sign-on';
  if (providers.ldap) return 'the directory';
  return null;
}
