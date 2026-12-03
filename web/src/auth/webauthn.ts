// Passkeys and security keys: the browser's credential API works with
// binary data, the gateway with JSON in which every binary value is a
// base64url string. These convert between the two; `passkey.ts` calls the
// browser.
import {translate, type TranslateFn} from '../i18n';

/** base64url, with or without padding, as bytes. */
export function base64urlToBuffer(value: string): ArrayBuffer {
  const base64 = value.replace(/-/g, '+').replace(/_/g, '/');
  const binary = atob(base64.padEnd(base64.length + ((4 - (base64.length % 4)) % 4), '='));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes.buffer;
}

/** Bytes as base64url without padding. */
export function bufferToBase64url(value: ArrayBuffer | ArrayBufferView): string {
  const bytes =
    value instanceof ArrayBuffer
      ? new Uint8Array(value)
      : new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  let binary = '';
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

type DescriptorJson = {id: string; type: string; transports?: string[]};

/** The gateway's options for creating a credential (`navigator.credentials.create`). */
export type CreationOptionsJson = {
  publicKey: Record<string, unknown> & {
    challenge: string;
    user: {id: string; name: string; displayName: string};
    excludeCredentials?: DescriptorJson[];
  };
};

/** The gateway's options for using a credential (`navigator.credentials.get`). */
export type RequestOptionsJson = {
  publicKey: Record<string, unknown> & {
    challenge: string;
    allowCredentials?: DescriptorJson[];
  };
  mediation?: string;
};

function descriptor(d: DescriptorJson): PublicKeyCredentialDescriptor {
  return {...d, id: base64urlToBuffer(d.id)} as PublicKeyCredentialDescriptor;
}

export function creationOptions(json: CreationOptionsJson): PublicKeyCredentialCreationOptions {
  const {publicKey} = json;
  return {
    ...publicKey,
    challenge: base64urlToBuffer(publicKey.challenge),
    user: {...publicKey.user, id: base64urlToBuffer(publicKey.user.id)},
    ...(publicKey.excludeCredentials && {excludeCredentials: publicKey.excludeCredentials.map(descriptor)}),
  } as PublicKeyCredentialCreationOptions;
}

export function requestOptions(json: RequestOptionsJson): PublicKeyCredentialRequestOptions {
  const {publicKey} = json;
  return {
    ...publicKey,
    challenge: base64urlToBuffer(publicKey.challenge),
    ...(publicKey.allowCredentials && {allowCredentials: publicKey.allowCredentials.map(descriptor)}),
  } as PublicKeyCredentialRequestOptions;
}

/** What `navigator.credentials.create` resolves to, as far as it is sent on. */
export type NewCredential = {
  id: string;
  rawId: ArrayBuffer;
  type: string;
  response: {
    attestationObject: ArrayBuffer;
    clientDataJSON: ArrayBuffer;
    getTransports?: () => string[];
  };
};

/** What `navigator.credentials.get` resolves to, as far as it is sent on. */
export type UsedCredential = {
  id: string;
  rawId: ArrayBuffer;
  type: string;
  response: {
    authenticatorData: ArrayBuffer;
    clientDataJSON: ArrayBuffer;
    signature: ArrayBuffer;
    userHandle: ArrayBuffer | null;
  };
};

/** A new credential, for the gateway to register. */
export type RegistrationJson = {
  id: string;
  rawId: string;
  type: string;
  response: {attestationObject: string; clientDataJSON: string; transports?: string[]};
  extensions: Record<string, never>;
};

/** A signed challenge, for the gateway to check. */
export type AssertionJson = {
  id: string;
  rawId: string;
  type: string;
  response: {authenticatorData: string; clientDataJSON: string; signature: string; userHandle: string | null};
  extensions: Record<string, never>;
};

export function registrationJson(credential: NewCredential): RegistrationJson {
  const {response} = credential;
  const transports = response.getTransports?.();
  return {
    id: credential.id,
    rawId: bufferToBase64url(credential.rawId),
    type: credential.type,
    response: {
      attestationObject: bufferToBase64url(response.attestationObject),
      clientDataJSON: bufferToBase64url(response.clientDataJSON),
      ...(transports && {transports}),
    },
    extensions: {},
  };
}

export function assertionJson(credential: UsedCredential): AssertionJson {
  const {response} = credential;
  return {
    id: credential.id,
    rawId: bufferToBase64url(credential.rawId),
    type: credential.type,
    response: {
      authenticatorData: bufferToBase64url(response.authenticatorData),
      clientDataJSON: bufferToBase64url(response.clientDataJSON),
      signature: bufferToBase64url(response.signature),
      userHandle: response.userHandle === null ? null : bufferToBase64url(response.userHandle),
    },
    extensions: {},
  };
}

function errorName(err: unknown): string | null {
  return typeof err === 'object' && err !== null && 'name' in err && typeof err.name === 'string'
    ? err.name
    : null;
}

/**
 * The person closed the browser's prompt, or let it time out: back to the
 * screen without an error.
 */
export function isCancelled(err: unknown): boolean {
  const name = errorName(err);
  return name === 'NotAllowedError' || name === 'AbortError';
}

/** What to tell the person when the browser refused; null for an error of another kind. */
export function browserErrorMessage(err: unknown, t: TranslateFn = translate): string | null {
  switch (errorName(err)) {
    case 'InvalidStateError':
      return t('auth.webauthn.invalidState');
    case 'SecurityError':
      return t('auth.webauthn.security');
    case 'NotSupportedError':
      return t('auth.webauthn.notSupported');
    default:
      return null;
  }
}
