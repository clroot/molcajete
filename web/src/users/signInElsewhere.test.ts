import {describe, expect, test} from 'bun:test';
import {signInElsewhere} from './signInElsewhere';

describe('signInElsewhere', () => {
  test('names single sign-on, the directory, both or neither', () => {
    const sso = {displayName: 'Keycloak'};
    expect(signInElsewhere({passwordLogin: true, oidc: null, ldap: false, passkeys: false})).toBeNull();
    expect(signInElsewhere({passwordLogin: true, oidc: sso, ldap: false, passkeys: false})).toBe(
      'single sign-on',
    );
    expect(signInElsewhere({passwordLogin: true, oidc: null, ldap: true, passkeys: false})).toBe(
      'the directory',
    );
    expect(signInElsewhere({passwordLogin: true, oidc: sso, ldap: true, passkeys: false})).toBe(
      'single sign-on or the directory',
    );
  });
});
