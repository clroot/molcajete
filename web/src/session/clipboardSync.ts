export type ClipboardReadAccess = 'granted' | 'prompt' | 'denied' | 'unsupported';

export type SyncTrigger = 'connect' | 'focus' | 'interaction' | 'explicit';

export type ClipboardEnvironment = {
  readText?: () => Promise<string>;
  writeText?: (text: string) => Promise<void>;
  hasFocus: () => boolean;
};

export type ClipboardSyncOptions = {
  env: ClipboardEnvironment;
  access: ClipboardReadAccess;
  enabled: boolean;
  connected: boolean;
  canCopy: boolean;
  canPaste: boolean;
  onSend: (text: string) => void;
  onRemoteWrite?: (ok: boolean, text: string) => void;
  onAccessChange?: (access: ClipboardReadAccess) => void;
};

/**
 * Coordinates bidirectional text clipboard sync between the browser and the
 * remote session while preventing echo loops, empty overwrites, and stale
 * overwrites after failed local writes.
 */
export class ClipboardSync {
  private options: ClipboardSyncOptions;
  private lastLocalText: string | null = null;
  private pendingRemoteWrite: string | null = null;
  private reading = false;
  private hasPrompted = false;

  constructor(options: ClipboardSyncOptions) {
    this.options = {...options};
  }

  update(
    partial: Partial<Pick<ClipboardSyncOptions, 'access' | 'enabled' | 'connected' | 'canCopy' | 'canPaste'>>,
  ): void {
    Object.assign(this.options, partial);
    if (!this.options.enabled || !this.options.canCopy) {
      this.pendingRemoteWrite = null;
    }
    if (!this.options.connected) {
      this.pendingRemoteWrite = null;
      this.lastLocalText = null;
    }
  }

  /**
   * Reads the local clipboard if allowed for `trigger` and sends changed
   * non-empty text to the remote session. Returns whether text was sent.
   */
  async syncLocal(trigger: SyncTrigger): Promise<boolean> {
    const {env, enabled, connected, canPaste, access} = this.options;
    if (!enabled || !connected || !canPaste || !env.readText || !env.hasFocus() || this.reading) {
      return false;
    }
    if (!this.allowsTrigger(access, trigger)) {
      return false;
    }

    this.reading = true;
    try {
      const text = await env.readText();
      if (this.options.access === 'prompt') {
        this.options.access = 'granted';
        this.options.onAccessChange?.('granted');
      }
      if (text === this.lastLocalText) {
        return false;
      }
      this.lastLocalText = text;
      if (text.length === 0) {
        return false;
      }
      if (!this.options.enabled || !this.options.connected || !this.options.canPaste) {
        return false;
      }
      this.options.onSend(text);
      return true;
    } catch {
      return false;
    } finally {
      this.reading = false;
    }
  }

  /**
   * Applies clipboard text copied on the remote side to the local clipboard,
   * deferring while the window lacks focus.
   */
  async handleRemote(text: string): Promise<void> {
    this.pendingRemoteWrite = null;
    if (!this.options.enabled || !this.options.canCopy) {
      return;
    }
    if (text === this.lastLocalText) {
      this.options.onRemoteWrite?.(true, text);
      return;
    }
    if (!this.options.env.writeText) {
      this.options.onRemoteWrite?.(false, text);
      return;
    }
    if (!this.options.env.hasFocus()) {
      this.pendingRemoteWrite = text;
      return;
    }
    await this.writeRemoteNow(text);
  }

  /**
   * Flushes any deferred remote clipboard write or syncs local changes when
   * the window or display regains focus.
   */
  async handleFocus(): Promise<void> {
    if (this.pendingRemoteWrite !== null) {
      const pending = this.pendingRemoteWrite;
      this.pendingRemoteWrite = null;
      if (
        this.options.enabled &&
        this.options.connected &&
        this.options.canPaste &&
        this.options.access === 'granted' &&
        this.options.env.readText &&
        this.options.env.hasFocus()
      ) {
        const sentLocal = await this.syncLocal('focus');
        if (sentLocal) {
          return;
        }
      }
      if (
        this.options.enabled &&
        this.options.canCopy &&
        this.options.env.writeText &&
        this.options.env.hasFocus()
      ) {
        await this.writeRemoteNow(pending);
      }
      return;
    }
    await this.syncLocal('focus');
  }

  /** Sends text from a browser `paste` event on the remote display. */
  handlePasteEvent(text: string): boolean {
    if (
      !this.options.enabled ||
      !this.options.connected ||
      !this.options.canPaste ||
      !text ||
      text === this.lastLocalText
    ) {
      return false;
    }
    this.lastLocalText = text;
    this.options.onSend(text);
    return true;
  }

  /** Records text known to have just been written to the local clipboard. */
  noteLocalWritten(text: string): void {
    this.lastLocalText = text;
  }

  /**
   * Records that the user edited the manual clipboard field so closing the
   * session menu does not immediately overwrite it with an unread local
   * clipboard value.
   */
  async noteManualSend(): Promise<void> {
    this.pendingRemoteWrite = null;
    if (
      this.lastLocalText === null &&
      this.options.access === 'granted' &&
      this.options.env.readText &&
      this.options.env.hasFocus() &&
      !this.reading
    ) {
      this.reading = true;
      try {
        const text = await this.options.env.readText();
        if (this.lastLocalText === null) {
          this.lastLocalText = text;
        }
      } catch {
        // Manual send still succeeds when reading fails.
      } finally {
        this.reading = false;
      }
    }
  }

  private allowsTrigger(access: ClipboardReadAccess, trigger: SyncTrigger): boolean {
    switch (access) {
      case 'granted':
        return true;
      case 'prompt':
        if (trigger === 'connect' || trigger === 'focus') return false;
        if (trigger === 'interaction') {
          if (this.hasPrompted) return false;
          this.hasPrompted = true;
          return true;
        }
        this.hasPrompted = true;
        return true;
      case 'denied':
        return false;
      case 'unsupported':
        return trigger === 'explicit';
    }
  }

  private async writeRemoteNow(text: string): Promise<void> {
    if (!this.options.env.writeText) {
      this.options.onRemoteWrite?.(false, text);
      return;
    }
    try {
      await this.options.env.writeText(text);
      this.lastLocalText = text;
      this.options.onRemoteWrite?.(true, text);
    } catch {
      // Leave lastLocalText untouched so stale local text is not echoed back,
      // and surface the copy failure if the caller wants to offer a retry.
      this.options.onRemoteWrite?.(false, text);
    }
  }
}

/**
 * Checks whether the browser exposes `clipboard-read` permission state for
 * silent background reads, and subscribes to permission state changes.
 */
export async function queryClipboardReadAccess(
  onChange?: (access: ClipboardReadAccess) => void,
): Promise<{access: ClipboardReadAccess; dispose: () => void}> {
  if (typeof navigator === 'undefined' || typeof navigator.clipboard?.readText !== 'function') {
    return {access: 'unsupported', dispose: () => {}};
  }
  try {
    const status = await navigator.permissions?.query({name: 'clipboard-read' as PermissionName});
    if (!status) {
      return {access: 'unsupported', dispose: () => {}};
    }
    const handleChange = () => {
      onChange?.(status.state as ClipboardReadAccess);
    };
    status.addEventListener('change', handleChange);
    return {
      access: status.state as ClipboardReadAccess,
      dispose: () => status.removeEventListener('change', handleChange),
    };
  } catch {
    return {access: 'unsupported', dispose: () => {}};
  }
}

function fallbackExecCopy(text: string): boolean {
  if (typeof document === 'undefined' || typeof document.execCommand !== 'function') {
    return false;
  }
  const onCopy = (e: ClipboardEvent) => {
    e.clipboardData?.setData('text/plain', text);
    e.preventDefault();
  };
  document.addEventListener('copy', onCopy, {capture: true});
  try {
    return document.execCommand('copy');
  } catch {
    return false;
  } finally {
    document.removeEventListener('copy', onCopy, {capture: true});
  }
}

/**
 * Writes text to the local clipboard via the async Clipboard API when
 * available, falling back to `execCommand('copy')` on plain HTTP or inside
 * user-gesture handlers where the async API is unavailable.
 */
export function writeTextWithFallback(text: string): Promise<boolean> {
  if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
    try {
      return navigator.clipboard.writeText(text).then(
        () => true,
        () => fallbackExecCopy(text),
      );
    } catch {
      // Fall through to execCommand('copy').
    }
  }
  return Promise.resolve(fallbackExecCopy(text));
}
