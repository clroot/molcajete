// Two-step sign-in: what the screens show of a secret, a QR code and recovery codes.
import {ApiError, type LoginResult, type MfaStep} from '../api';

/** Few enough recovery codes left to suggest making new ones. */
export const FEW_RECOVERY_CODES = 3;

/** The password was right, and a code comes next. */
export function isMfaStep(result: LoginResult): result is MfaStep {
  return 'mfa' in result;
}

/** A secret to type into an authenticator app by hand, in blocks of four: `ABCD EFGH IJ`. */
export function groupSecret(secret: string): string {
  return (secret.replace(/\s+/g, '').match(/.{1,4}/g) ?? []).join(' ');
}

/** The QR code's SVG document as an image source. */
export function qrImageSrc(svg: string): string {
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
}

/** The text file of recovery codes, one per line. */
export function recoveryCodesText(codes: string[], account: string): string {
  return [
    `molcajete recovery codes for ${account}`,
    'Each code signs you in once, instead of a code from your authenticator app.',
    '',
    ...codes,
    '',
  ].join('\n');
}

export function hasFewRecoveryCodes(left: number): boolean {
  return left <= FEW_RECOVERY_CODES;
}

/**
 * The code step of a sign-in can no longer go on (it took too long, or
 * took too many codes): start again from the password. A wrong code, or
 * too many attempts for now, keeps the step.
 */
export function isSignInExpired(err: unknown): boolean {
  return err instanceof ApiError && err.status === 410;
}

/** Saves `text` as a file through the browser's download. */
export function downloadText(fileName: string, text: string) {
  const url = URL.createObjectURL(new Blob([text], {type: 'text/plain'}));
  const link = document.createElement('a');
  link.href = url;
  link.download = fileName;
  link.click();
  URL.revokeObjectURL(url);
}
