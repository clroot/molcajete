// Passkey ceremonies: the gateway starts one, the browser asks the person
// for their passkey or security key, and the gateway finishes it.
import type {MfaMethods} from '../api';
import {
  assertionJson,
  browserErrorMessage,
  creationOptions,
  isCancelled,
  registrationJson,
  requestOptions,
  type AssertionJson,
  type CreationOptionsJson,
  type NewCredential,
  type RegistrationJson,
  type RequestOptionsJson,
  type UsedCredential,
} from './webauthn';

/** A ceremony the gateway started: its id, and the options for the browser. */
export type Ceremony<Options> = {ceremonyId: string; options: Options};

/** The browser can use passkeys and security keys. */
export function canUsePasskeys(): boolean {
  return typeof window !== 'undefined' && 'PublicKeyCredential' in window && !!navigator.credentials;
}

/** The passkey step can run: the account has one for this address, and the browser can use it. */
export function hasPasskeyStep(methods: MfaMethods): boolean {
  return methods.passkey && canUsePasskeys();
}

/** A passkey can be set up while signing in, here and in this browser. */
export function hasPasskeySetup(methods: MfaMethods): boolean {
  return methods.passkeySetup && canUsePasskeys();
}

/** Rethrows what the browser refused in words for the person. */
function browserError(err: unknown): never {
  const message = browserErrorMessage(err);
  throw message === null ? err : new Error(message);
}

/**
 * Signs in (or confirms) with a passkey: `start`, the browser's prompt,
 * then `finish` with the signed challenge. Null when the person cancelled
 * the prompt.
 */
export async function askForPasskey<T>(
  start: () => Promise<Ceremony<RequestOptionsJson>>,
  finish: (ceremonyId: string, credential: AssertionJson) => Promise<T>,
): Promise<T | null> {
  const {ceremonyId, options} = await start();
  let credential: Credential | null;
  try {
    credential = await navigator.credentials.get({publicKey: requestOptions(options)});
  } catch (err) {
    if (isCancelled(err)) return null;
    browserError(err);
  }
  if (credential === null) return null;
  return finish(ceremonyId, assertionJson(credential as unknown as UsedCredential));
}

/**
 * Adds a passkey: `start`, the browser's prompt to make one, then `finish`
 * with the new credential. Null when the person cancelled the prompt.
 */
export async function createPasskey<T>(
  start: () => Promise<Ceremony<CreationOptionsJson>>,
  finish: (ceremonyId: string, credential: RegistrationJson) => Promise<T>,
): Promise<T | null> {
  const {ceremonyId, options} = await start();
  let credential: Credential | null;
  try {
    credential = await navigator.credentials.create({publicKey: creationOptions(options)});
  } catch (err) {
    if (isCancelled(err)) return null;
    browserError(err);
  }
  if (credential === null) return null;
  return finish(ceremonyId, registrationJson(credential as unknown as NewCredential));
}
