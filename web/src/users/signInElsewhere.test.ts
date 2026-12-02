import {describe, expect, test} from 'bun:test';
import {signInElsewhere} from './signInElsewhere';

describe('signInElsewhere', () => {
  test('names single sign-on, the directory, both or neither', () => {
    const sso = {displayName: 'Keycloak'};
    expect(signInElsewhere({passwordLogin: true, oidc: null, ldap: false})).toBeNull();
    expect(signInElsewhere({passwordLogin: true, oidc: sso, ldap: false})).toBe('single sign-on');
    expect(signInElsewhere({passwordLogin: true, oidc: null, ldap: true})).toBe('the directory');
    expect(signInElsewhere({passwordLogin: true, oidc: sso, ldap: true})).toBe(
      'single sign-on or the directory',
    );
  });
});
