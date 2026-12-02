import {describe, expect, test} from 'bun:test';
import {
  assertionJson,
  base64urlToBuffer,
  browserErrorMessage,
  bufferToBase64url,
  creationOptions,
  isCancelled,
  registrationJson,
  requestOptions,
} from './webauthn';

const bytes = (...values: number[]) => new Uint8Array(values).buffer;
const list = (buffer: ArrayBuffer | BufferSource | undefined) =>
  Array.from(new Uint8Array(buffer as ArrayBuffer));

describe('base64url', () => {
  test('encodes without padding, with URL-safe letters', () => {
    expect(bufferToBase64url(bytes(0xfb, 0xff))).toBe('-_8');
    expect(bufferToBase64url(bytes(1, 2, 3))).toBe('AQID');
    expect(bufferToBase64url(bytes())).toBe('');
  });

  test('decodes with or without padding', () => {
    expect(list(base64urlToBuffer('-_8'))).toEqual([0xfb, 0xff]);
    expect(list(base64urlToBuffer('-_8='))).toEqual([0xfb, 0xff]);
    expect(list(base64urlToBuffer('AQID'))).toEqual([1, 2, 3]);
    expect(list(base64urlToBuffer(''))).toEqual([]);
  });

  test('round-trips every byte value', () => {
    const all = new Uint8Array(256).map((_, i) => i);
    expect(list(base64urlToBuffer(bufferToBase64url(all.buffer)))).toEqual(Array.from(all));
  });

  test('encodes only the viewed part of a typed array', () => {
    const view = new Uint8Array(bytes(9, 1, 2, 3, 9), 1, 3);
    expect(bufferToBase64url(view)).toBe('AQID');
  });
});

describe('options', () => {
  test('turns the binary fields of creation options into bytes', () => {
    const options = creationOptions({
      publicKey: {
        rp: {id: 'example.com', name: 'molcajete'},
        user: {id: 'AQID', name: 'ana', displayName: 'ana'},
        challenge: 'BAUG',
        pubKeyCredParams: [{type: 'public-key', alg: -7}],
        excludeCredentials: [{id: 'Bwg', type: 'public-key', transports: ['usb']}],
      },
    });
    expect(list(options.challenge)).toEqual([4, 5, 6]);
    expect(list(options.user.id)).toEqual([1, 2, 3]);
    expect(options.user.name).toBe('ana');
    expect(options.rp).toEqual({id: 'example.com', name: 'molcajete'});
    expect(options.excludeCredentials?.map(d => list(d.id))).toEqual([[7, 8]]);
    expect(options.excludeCredentials?.[0].transports).toEqual(['usb']);
  });

  test('leaves out credential lists the gateway did not send', () => {
    const options = creationOptions({
      publicKey: {user: {id: 'AQID', name: 'ana', displayName: 'ana'}, challenge: 'BAUG'},
    });
    expect('excludeCredentials' in options).toBe(false);
    expect('allowCredentials' in requestOptions({publicKey: {challenge: 'BAUG'}})).toBe(false);
  });

  test('turns the binary fields of request options into bytes', () => {
    const options = requestOptions({
      publicKey: {
        challenge: 'BAUG',
        rpId: 'example.com',
        allowCredentials: [{id: 'Bwg', type: 'public-key'}],
        userVerification: 'preferred',
      },
      mediation: 'conditional',
    });
    expect(list(options.challenge)).toEqual([4, 5, 6]);
    expect(options.rpId).toBe('example.com');
    expect(options.userVerification).toBe('preferred');
    expect(options.allowCredentials?.map(d => list(d.id))).toEqual([[7, 8]]);
    expect('mediation' in options).toBe(false);
  });
});

describe('credentials', () => {
  test('sends a new credential as base64url, with its transports', () => {
    const json = registrationJson({
      id: 'Bwg',
      rawId: bytes(7, 8),
      type: 'public-key',
      response: {
        attestationObject: bytes(1),
        clientDataJSON: bytes(2),
        getTransports: () => ['internal', 'hybrid'],
      },
    });
    expect(json).toEqual({
      id: 'Bwg',
      rawId: 'Bwg',
      type: 'public-key',
      response: {attestationObject: 'AQ', clientDataJSON: 'Ag', transports: ['internal', 'hybrid']},
      extensions: {},
    });
  });

  test('leaves out transports a browser cannot tell', () => {
    const json = registrationJson({
      id: 'Bwg',
      rawId: bytes(7, 8),
      type: 'public-key',
      response: {attestationObject: bytes(1), clientDataJSON: bytes(2)},
    });
    expect('transports' in json.response).toBe(false);
  });

  test('sends a signed challenge as base64url', () => {
    const base = {
      id: 'Bwg',
      rawId: bytes(7, 8),
      type: 'public-key',
      response: {
        authenticatorData: bytes(1),
        clientDataJSON: bytes(2),
        signature: bytes(3),
        userHandle: bytes(4) as ArrayBuffer | null,
      },
    };
    expect(assertionJson(base)).toEqual({
      id: 'Bwg',
      rawId: 'Bwg',
      type: 'public-key',
      response: {authenticatorData: 'AQ', clientDataJSON: 'Ag', signature: 'Aw', userHandle: 'BA'},
      extensions: {},
    });
    const noHandle = assertionJson({...base, response: {...base.response, userHandle: null}});
    expect(noHandle.response.userHandle).toBeNull();
  });
});

describe('browser errors', () => {
  const error = (name: string) => Object.assign(new Error('browser message'), {name});

  test('treats a closed or timed-out prompt as cancelled', () => {
    expect(isCancelled(error('NotAllowedError'))).toBe(true);
    expect(isCancelled(error('AbortError'))).toBe(true);
    expect(isCancelled(error('InvalidStateError'))).toBe(false);
    expect(isCancelled(new Error('offline'))).toBe(false);
    expect(isCancelled(null)).toBe(false);
  });

  test('explains what the browser refused', () => {
    expect(browserErrorMessage(error('InvalidStateError'))).toContain('already set up');
    expect(browserErrorMessage(error('SecurityError'))).toContain('this address');
    expect(browserErrorMessage(error('NotSupportedError'))).not.toBeNull();
    expect(browserErrorMessage(new Error('offline'))).toBeNull();
    expect(browserErrorMessage('text')).toBeNull();
  });
});
