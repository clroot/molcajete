import {translate, type TranslateFn} from '../i18n';

/** Must match MIN_PASSWORD_LENGTH in crates/gateway/src/auth.rs. */
export const MIN_PASSWORD_LENGTH = 8;

export function passwordRule(t: TranslateFn = translate): string {
  return t('auth.password.rule', {min: MIN_PASSWORD_LENGTH});
}

export const PASSWORD_RULE = passwordRule();

export function isPasswordTooShort(password: string) {
  return password !== '' && password.length < MIN_PASSWORD_LENGTH;
}
