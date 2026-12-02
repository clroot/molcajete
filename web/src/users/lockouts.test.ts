import {describe, expect, test} from 'bun:test';
import {describeLockout, remaining, unlockTarget, unlockedUserText} from './lockouts';

const NOW = 1_700_000_000_000;
const MINUTE = 60_000;

describe('remaining', () => {
  test('rounds up to whole minutes under an hour', () => {
    expect(remaining(NOW + 30_000, NOW)).toBe('for less than a minute');
    expect(remaining(NOW - 1, NOW)).toBe('for less than a minute');
    expect(remaining(NOW + MINUTE, NOW)).toBe('for 1 more minute');
    expect(remaining(NOW + 3 * MINUTE + 1, NOW)).toBe('for 4 more minutes');
    expect(remaining(NOW + 59 * MINUTE, NOW)).toBe('for 59 more minutes');
  });

  test('gives about whole hours from an hour on', () => {
    expect(remaining(NOW + 60 * MINUTE, NOW)).toBe('for about 1 more hour');
    expect(remaining(NOW + 150 * MINUTE, NOW)).toBe('for about 3 more hours');
  });
});

describe('describeLockout', () => {
  test('names the kind of lockout and how long it lasts', () => {
    expect(describeLockout({kind: 'username', key: 'alice', until: NOW + 4 * MINUTE}, NOW)).toBe(
      'Username, locked for 4 more minutes',
    );
    expect(describeLockout({kind: 'address', key: '203.0.113.7', until: NOW + 10_000}, NOW)).toBe(
      'Address, locked for less than a minute',
    );
  });
});

describe('unlockTarget', () => {
  test('unlocks the username or the address', () => {
    expect(unlockTarget({kind: 'username', key: 'alice', until: NOW})).toEqual({username: 'alice'});
    expect(unlockTarget({kind: 'address', key: '203.0.113.7', until: NOW})).toEqual({address: '203.0.113.7'});
  });
});

describe('unlockedUserText', () => {
  test('names the user', () => {
    expect(unlockedUserText('alice')).toBe('Unlocked alice. They can sign in again.');
  });
});
