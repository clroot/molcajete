import {describe, expect, test} from 'bun:test';
import {ApiError, type Me} from '../api';
import {
  groupSecret,
  hasFewRecoveryCodes,
  hasTwoStep,
  isLastPasskey,
  isPasskeyNameTooLong,
  MAX_PASSKEY_NAME,
  isMfaStep,
  isTwoStepOn,
  isSignInExpired,
  qrImageSrc,
  recoveryCodesText,
} from './mfa';

describe('two-step sign-in', () => {
  test('tells a code step from a signed-in user', () => {
    const methods = {passkey: false, totp: true, recoveryCode: true, passkeySetup: false};
    expect(isMfaStep({mfa: 'verify', methods})).toBe(true);
    expect(isMfaStep({mfa: 'enroll', methods})).toBe(true);
    expect(isMfaStep({id: 'u1', username: 'ana'} as Me)).toBe(false);
  });

  test('groups a secret in blocks of four', () => {
    expect(groupSecret('JBSWY3DPEHPK3PXPAB')).toBe('JBSW Y3DP EHPK 3PXP AB');
    expect(groupSecret('JBSW Y3DP')).toBe('JBSW Y3DP');
    expect(groupSecret('')).toBe('');
  });

  test('makes the QR code an image source', () => {
    const src = qrImageSrc('<svg xmlns="http://www.w3.org/2000/svg"><rect fill="#fff"/></svg>');
    expect(src.startsWith('data:image/svg+xml;utf8,')).toBe(true);
    expect(src).not.toContain('#');
    expect(src).not.toContain('<');
  });

  test('writes recovery codes one per line', () => {
    const text = recoveryCodesText(['abcde-fghij', 'klmno-pqrst'], 'ana');
    expect(text).toContain('ana');
    expect(text.split('\n')).toContain('abcde-fghij');
    expect(text.split('\n')).toContain('klmno-pqrst');
  });

  test('is on with an authenticator app or a passkey', () => {
    expect(hasTwoStep({totpEnabled: false, passkeyCount: 0})).toBe(false);
    expect(hasTwoStep({totpEnabled: true, passkeyCount: 0})).toBe(true);
    expect(hasTwoStep({totpEnabled: false, passkeyCount: 2})).toBe(true);
    expect(isTwoStepOn({enabled: false, passkeyCount: 0})).toBe(false);
    expect(isTwoStepOn({enabled: false, passkeyCount: 1})).toBe(true);
    expect(isTwoStepOn({enabled: true, passkeyCount: 0})).toBe(true);
  });

  test('knows when a passkey is the last second step', () => {
    expect(isLastPasskey({enabled: false, passkeyCount: 1})).toBe(true);
    expect(isLastPasskey({enabled: false, passkeyCount: 2})).toBe(false);
    expect(isLastPasskey({enabled: true, passkeyCount: 1})).toBe(false);
  });

  test('limits a passkey name to 64 characters', () => {
    expect(isPasskeyNameTooLong('a'.repeat(MAX_PASSKEY_NAME))).toBe(false);
    expect(isPasskeyNameTooLong(` ${'a'.repeat(MAX_PASSKEY_NAME)} `)).toBe(false);
    expect(isPasskeyNameTooLong('a'.repeat(MAX_PASSKEY_NAME + 1))).toBe(true);
    expect(isPasskeyNameTooLong('🔑'.repeat(MAX_PASSKEY_NAME))).toBe(false);
  });

  test('warns when three codes or fewer are left', () => {
    expect(hasFewRecoveryCodes(4)).toBe(false);
    expect(hasFewRecoveryCodes(3)).toBe(true);
    expect(hasFewRecoveryCodes(0)).toBe(true);
  });

  test('goes back to the password only when the sign-in expired', () => {
    expect(isSignInExpired(new ApiError(401, 'Incorrect code.'))).toBe(false);
    expect(isSignInExpired(new ApiError(429, 'Too many attempts.'))).toBe(false);
    expect(isSignInExpired(new ApiError(400, 'That code does not match.'))).toBe(false);
    expect(isSignInExpired(new ApiError(410, 'This sign-in has expired. Sign in again.'))).toBe(true);
    expect(isSignInExpired(new Error('offline'))).toBe(false);
  });
});
