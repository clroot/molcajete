import {describe, expect, test} from 'bun:test';
import {ClipboardSync, type ClipboardReadAccess} from './clipboardSync';

function createHarness(overrides?: {
  local?: string;
  focused?: boolean;
  access?: ClipboardReadAccess;
  enabled?: boolean;
  connected?: boolean;
  canCopy?: boolean;
  canPaste?: boolean;
  readFails?: boolean;
  writeFails?: boolean;
}) {
  const state = {
    local: overrides?.local ?? '',
    focused: overrides?.focused ?? true,
    readCalls: 0,
    writeCalls: [] as string[],
    sent: [] as string[],
    remoteWrites: [] as Array<{ok: boolean; text: string}>,
    accessChanges: [] as ClipboardReadAccess[],
    readFails: overrides?.readFails ?? false,
    writeFails: overrides?.writeFails ?? false,
  };

  const sync = new ClipboardSync({
    env: {
      readText: async () => {
        state.readCalls += 1;
        if (state.readFails) throw new Error('read denied');
        return state.local;
      },
      writeText: async (text: string) => {
        state.writeCalls.push(text);
        if (state.writeFails) throw new Error('write blocked');
        state.local = text;
      },
      hasFocus: () => state.focused,
    },
    access: overrides?.access ?? 'granted',
    enabled: overrides?.enabled ?? true,
    connected: overrides?.connected ?? true,
    canCopy: overrides?.canCopy ?? true,
    canPaste: overrides?.canPaste ?? true,
    onSend: text => state.sent.push(text),
    onRemoteWrite: (ok, text) => state.remoteWrites.push({ok, text}),
    onAccessChange: access => state.accessChanges.push(access),
  });

  return {state, sync};
}

describe('ClipboardSync', () => {
  test('syncs non-empty local clipboard on connect, focus, and interaction without duplicates', async () => {
    const {state, sync} = createHarness({local: 'hello'});

    expect(await sync.syncLocal('connect')).toBe(true);
    expect(state.sent).toEqual(['hello']);

    // Unchanged local text is deduplicated across triggers.
    expect(await sync.syncLocal('focus')).toBe(false);
    expect(await sync.syncLocal('interaction')).toBe(false);
    expect(state.sent).toEqual(['hello']);

    state.local = 'updated on focus';
    expect(await sync.syncLocal('focus')).toBe(true);
    expect(state.sent).toEqual(['hello', 'updated on focus']);

    state.local = 'updated on click';
    expect(await sync.syncLocal('interaction')).toBe(true);
    expect(state.sent).toEqual(['hello', 'updated on focus', 'updated on click']);
  });

  test('ignores empty local clipboard and still sends text when it returns', async () => {
    const {state, sync} = createHarness({local: 'first'});
    expect(await sync.syncLocal('connect')).toBe(true);

    // Local clipboard holds an image or non-text item (readText resolves to '').
    state.local = '';
    expect(await sync.syncLocal('focus')).toBe(false);
    expect(state.sent).toEqual(['first']);

    // Copying the same text again later sends it because lastLocalText became ''.
    state.local = 'first';
    expect(await sync.syncLocal('focus')).toBe(true);
    expect(state.sent).toEqual(['first', 'first']);
  });

  test('prevents echo loops after writing remote clipboard text locally', async () => {
    const {state, sync} = createHarness({local: 'local'});
    await sync.handleRemote('from-remote');

    expect(state.writeCalls).toEqual(['from-remote']);
    expect(state.remoteWrites).toEqual([{ok: true, text: 'from-remote'}]);

    // Returning focus reads 'from-remote' and does not echo it back.
    expect(await sync.syncLocal('focus')).toBe(false);
    expect(state.sent).toEqual([]);
  });

  test('does not overwrite remote clipboard with stale local text when writeText fails', async () => {
    const {state, sync} = createHarness({local: 'stale-local', writeFails: true});
    expect(await sync.syncLocal('connect')).toBe(true);
    expect(state.sent).toEqual(['stale-local']);

    // Remote copy fails to write locally; local still holds 'stale-local'.
    await sync.handleRemote('remote-copy');
    expect(state.remoteWrites).toEqual([{ok: false, text: 'remote-copy'}]);
    expect(state.local).toBe('stale-local');

    // Focusing again still sees 'stale-local' == lastLocalText, so it does not overwrite remote.
    expect(await sync.syncLocal('focus')).toBe(false);
    expect(state.sent).toEqual(['stale-local']);

    // A genuinely new local copy is still sent.
    state.local = 'fresh-local';
    expect(await sync.syncLocal('focus')).toBe(true);
    expect(state.sent).toEqual(['stale-local', 'fresh-local']);
  });

  test('defers remote writes while unfocused and flushes on focus unless local changed', async () => {
    const {state, sync} = createHarness({local: 'initial', focused: true});
    expect(await sync.syncLocal('connect')).toBe(true);
    state.focused = false;

    await sync.handleRemote('from-remote');

    expect(state.writeCalls).toEqual([]);
    expect(state.remoteWrites).toEqual([]);

    // Window regains focus with no new local copy -> flushes deferred remote write.
    state.focused = true;
    await sync.handleFocus();
    expect(state.writeCalls).toEqual(['from-remote']);
    expect(state.remoteWrites).toEqual([{ok: true, text: 'from-remote'}]);

    // Now test the case where the user copied new local text while unfocused.
    state.focused = false;
    await sync.handleRemote('older-remote');
    expect(state.writeCalls).toEqual(['from-remote']);

    state.local = 'newer-local';
    state.focused = true;
    await sync.handleFocus();
    expect(state.sent).toEqual(['initial', 'newer-local']);
    expect(state.writeCalls).toEqual(['from-remote']);
  });

  test('gates background reads by clipboard-read permission state', async () => {
    // 'prompt': skips connect/focus, prompts once on interaction, upgrades on resolve, allows explicit.
    const promptHarness = createHarness({local: 'clip', access: 'prompt'});
    expect(await promptHarness.sync.syncLocal('connect')).toBe(false);
    expect(await promptHarness.sync.syncLocal('focus')).toBe(false);
    expect(promptHarness.state.readCalls).toBe(0);

    // First interaction prompts and succeeds -> upgrades to 'granted'.
    expect(await promptHarness.sync.syncLocal('interaction')).toBe(true);
    expect(promptHarness.state.accessChanges).toEqual(['granted']);
    expect(promptHarness.state.sent).toEqual(['clip']);

    // If the user dismissed the prompt (read fails), a second interaction does not re-prompt.
    const dismissed = createHarness({local: 'clip', access: 'prompt', readFails: true});
    expect(await dismissed.sync.syncLocal('interaction')).toBe(false);
    expect(dismissed.state.readCalls).toBe(1);
    dismissed.state.readFails = false;
    expect(await dismissed.sync.syncLocal('interaction')).toBe(false);
    expect(dismissed.state.readCalls).toBe(1);
    // Explicit button still works.
    expect(await dismissed.sync.syncLocal('explicit')).toBe(true);
    expect(dismissed.state.readCalls).toBe(2);
    expect(dismissed.state.accessChanges).toEqual(['granted']);

    // 'denied': never calls readText even on explicit.
    const denied = createHarness({local: 'clip', access: 'denied'});
    for (const trigger of ['connect', 'focus', 'interaction', 'explicit'] as const) {
      expect(await denied.sync.syncLocal(trigger)).toBe(false);
    }
    expect(denied.state.readCalls).toBe(0);

    // 'unsupported': avoids click/focus popups (Firefox/Safari) and only reads on explicit.
    const unsupported = createHarness({local: 'clip', access: 'unsupported'});
    expect(await unsupported.sync.syncLocal('connect')).toBe(false);
    expect(await unsupported.sync.syncLocal('focus')).toBe(false);
    expect(await unsupported.sync.syncLocal('interaction')).toBe(false);
    expect(unsupported.state.readCalls).toBe(0);
    expect(await unsupported.sync.syncLocal('explicit')).toBe(true);
    expect(unsupported.state.sent).toEqual(['clip']);
  });

  test('respects enabled, canCopy, canPaste, and connected restrictions', async () => {
    const {state, sync} = createHarness({local: 'hello', enabled: false});
    expect(await sync.syncLocal('connect')).toBe(false);
    await sync.handleRemote('remote');
    expect(state.sent).toEqual([]);
    expect(state.writeCalls).toEqual([]);

    sync.update({enabled: true, canCopy: false, canPaste: false});
    expect(await sync.syncLocal('connect')).toBe(false);
    await sync.handleRemote('remote');
    expect(state.sent).toEqual([]);
    expect(state.writeCalls).toEqual([]);

    sync.update({canCopy: true, canPaste: true, connected: false});
    expect(await sync.syncLocal('connect')).toBe(false);
    expect(sync.handlePasteEvent('pasted')).toBe(false);
  });

  test('noteManualSend prevents pre-existing local clipboard from overwriting manual input', async () => {
    const {state, sync} = createHarness({local: 'old-local'});
    await sync.noteManualSend();
    expect(state.sent).toEqual([]);

    // Closing the menu triggers focus, which must not send 'old-local'.
    expect(await sync.syncLocal('focus')).toBe(false);
    expect(state.sent).toEqual([]);

    // Copying something new locally later still syncs normally.
    state.local = 'new-local';
    expect(await sync.syncLocal('focus')).toBe(true);
    expect(state.sent).toEqual(['new-local']);
  });

  test('handlePasteEvent sends non-empty text and deduplicates', () => {
    const {state, sync} = createHarness();
    expect(sync.handlePasteEvent('')).toBe(false);
    expect(sync.handlePasteEvent('pasted')).toBe(true);
    expect(sync.handlePasteEvent('pasted')).toBe(false);
    expect(state.sent).toEqual(['pasted']);
  });

  test('reconnect resets lastLocalText so local clipboard syncs again', async () => {
    const {state, sync} = createHarness({local: 'carry-over'});
    expect(await sync.syncLocal('connect')).toBe(true);
    expect(state.sent).toEqual(['carry-over']);

    sync.update({connected: false});
    sync.update({connected: true});
    expect(await sync.syncLocal('connect')).toBe(true);
    expect(state.sent).toEqual(['carry-over', 'carry-over']);
  });
});
