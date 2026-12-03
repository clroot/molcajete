import {useCallback, useEffect, useRef, useState, type RefObject} from 'react';
import {
  ClipboardSync,
  queryClipboardReadAccess,
  type ClipboardEnvironment,
  type ClipboardReadAccess,
} from './clipboardSync';
import {readPreference, writePreference} from './storage';

const syncPreferenceKey = (connectionId: string) => `clipboardSync.${connectionId}`;

/** Per-connection browser preference for automatic clipboard sync (on by default). */
export function useClipboardSyncPreference(connectionId: string) {
  const [enabled, setEnabled] = useState(() =>
    Boolean(readPreference<unknown>(syncPreferenceKey(connectionId), true)),
  );
  const set = useCallback(
    (value: boolean) => {
      setEnabled(value);
      writePreference(syncPreferenceKey(connectionId), value);
    },
    [connectionId],
  );
  return [enabled, set] as const;
}

type Options = {
  displayRef: RefObject<HTMLDivElement | null>;
  enabled: boolean;
  isConnected: boolean;
  canCopy: boolean;
  canPaste: boolean;
  isTerminal: boolean;
  onSend: (text: string) => void;
  onRemoteWrite?: (ok: boolean, text: string) => void;
};

function browserClipboardEnv(): ClipboardEnvironment {
  return {
    readText:
      typeof navigator !== 'undefined' && typeof navigator.clipboard?.readText === 'function'
        ? () => navigator.clipboard.readText()
        : undefined,
    writeText:
      typeof navigator !== 'undefined' && typeof navigator.clipboard?.writeText === 'function'
        ? text => navigator.clipboard.writeText(text)
        : undefined,
    hasFocus: () => typeof document !== 'undefined' && document.hasFocus(),
  };
}

/**
 * Wires `ClipboardSync` to browser focus, visibility, display interaction,
 * paste events, and `clipboard-read` permission state.
 */
export function useClipboardSync({
  displayRef,
  enabled,
  isConnected,
  canCopy,
  canPaste,
  isTerminal,
  onSend,
  onRemoteWrite,
}: Options) {
  const [readAccess, setReadAccess] = useState<ClipboardReadAccess>('unsupported');
  const syncRef = useRef<ClipboardSync | null>(null);
  const callbacksRef = useRef({onSend, onRemoteWrite});
  const stateRef = useRef({access: readAccess, enabled, isConnected, canCopy, canPaste});

  useEffect(() => {
    callbacksRef.current = {onSend, onRemoteWrite};
  }, [onSend, onRemoteWrite]);

  useEffect(() => {
    stateRef.current = {access: readAccess, enabled, isConnected, canCopy, canPaste};
  }, [readAccess, enabled, isConnected, canCopy, canPaste]);

  useEffect(() => {
    let active = true;
    let disposePermission = () => {};

    const initial = stateRef.current;
    const sync = new ClipboardSync({
      env: browserClipboardEnv(),
      access: initial.access,
      enabled: initial.enabled,
      connected: initial.isConnected,
      canCopy: initial.canCopy,
      canPaste: initial.canPaste,
      onSend: text => callbacksRef.current.onSend(text),
      onRemoteWrite: (ok, text) => callbacksRef.current.onRemoteWrite?.(ok, text),
      onAccessChange: access => {
        if (active) setReadAccess(access);
      },
    });
    syncRef.current = sync;

    const onWindowFocus = () => {
      void sync.handleFocus();
    };
    const onVisibilityChange = () => {
      if (document.visibilityState === 'visible') {
        void sync.handleFocus();
      }
    };
    window.addEventListener('focus', onWindowFocus);
    document.addEventListener('visibilitychange', onVisibilityChange);

    void queryClipboardReadAccess(access => {
      if (active) setReadAccess(access);
    }).then(result => {
      if (active) {
        disposePermission = result.dispose;
        setReadAccess(result.access);
      } else {
        result.dispose();
      }
    });

    return () => {
      active = false;
      disposePermission();
      window.removeEventListener('focus', onWindowFocus);
      document.removeEventListener('visibilitychange', onVisibilityChange);
      syncRef.current = null;
    };
  }, []);

  useEffect(() => {
    const sync = syncRef.current;
    if (!sync) return;
    sync.update({
      access: readAccess,
      enabled,
      connected: isConnected,
      canCopy,
      canPaste,
    });
    if (isConnected && enabled && canPaste && readAccess === 'granted') {
      void sync.syncLocal('connect');
    }
  }, [readAccess, enabled, isConnected, canCopy, canPaste]);

  useEffect(() => {
    const display = displayRef.current;
    if (!display) return;

    const onPointerDown = () => {
      void syncRef.current?.syncLocal('interaction');
    };
    const onFocusIn = () => {
      void syncRef.current?.syncLocal('focus');
    };
    const onPaste = (e: ClipboardEvent) => {
      if (isTerminal) return;
      const text = e.clipboardData?.getData('text/plain');
      if (text) syncRef.current?.handlePasteEvent(text);
    };

    display.addEventListener('pointerdown', onPointerDown, {capture: true, passive: true});
    display.addEventListener('focusin', onFocusIn);
    display.addEventListener('paste', onPaste);
    return () => {
      display.removeEventListener('pointerdown', onPointerDown, {capture: true});
      display.removeEventListener('focusin', onFocusIn);
      display.removeEventListener('paste', onPaste);
    };
  }, [displayRef, isTerminal]);

  useEffect(() => {
    const display = displayRef.current;
    if (!display || readAccess !== 'prompt') return;
    const onKeyDown = () => {
      void syncRef.current?.syncLocal('interaction');
    };
    display.addEventListener('keydown', onKeyDown, {capture: true, passive: true});
    return () => {
      display.removeEventListener('keydown', onKeyDown, {capture: true});
    };
  }, [displayRef, readAccess]);

  const handleRemoteClipboard = useCallback((text: string) => {
    void syncRef.current?.handleRemote(text);
  }, []);

  const requestReadAccess = useCallback(() => {
    const sync = syncRef.current;
    if (!sync) return;
    // Allow immediate sync when called from the toggle-on click gesture.
    sync.update({enabled: true});
    void sync.syncLocal('explicit');
  }, []);

  const noteLocalWritten = useCallback((text: string) => {
    syncRef.current?.noteLocalWritten(text);
  }, []);

  const noteManualSend = useCallback(() => {
    void syncRef.current?.noteManualSend();
  }, []);

  return {
    readAccess,
    handleRemoteClipboard,
    requestReadAccess,
    noteLocalWritten,
    noteManualSend,
  };
}
