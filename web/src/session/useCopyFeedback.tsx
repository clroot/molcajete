import {useCallback, useEffect, useRef} from 'react';
import {useToast} from '@astryxdesign/core/Toast';
import {Kbd} from '@astryxdesign/core/Kbd';
import {Button} from '@astryxdesign/core/Button';
import {translate} from '../i18n';
import {formatParts} from '../i18n/formatParts';
import {writeTextWithFallback} from './clipboardSync';
import {terminalKeys} from './terminal';

const TOAST_ID = 'terminal-copy';

/**
 * Feedback for remote-to-local clipboard writes and terminal copy shortcuts.
 * When automatic writing is blocked by the browser (e.g. outside a user
 * gesture or without focus), offers a one-click Copy toast button.
 */
export function useCopyFeedback(
  isTerminal: boolean,
  hasKeyboard = true,
  onManualCopy?: (text: string) => void,
) {
  const showToast = useToast();
  const latest = useRef({showToast, isTerminal, hasKeyboard, onManualCopy});
  useEffect(() => {
    latest.current = {showToast, isTerminal, hasKeyboard, onManualCopy};
  }, [showToast, isTerminal, hasKeyboard, onManualCopy]);

  const report = useCallback((copied: boolean, fromSelection: boolean) => {
    const {showToast: toast} = latest.current;
    if (copied) {
      toast({body: translate('session.copy.copiedToast'), uniqueID: TOAST_ID, autoHideDuration: 2000});
      return;
    }
    toast({
      body: fromSelection
        ? formatParts(translate('session.copy.blockedWithShortcut'), {
            key: <Kbd keys={terminalKeys.copy} />,
          })
        : translate('session.copy.blocked'),
      type: 'error',
      uniqueID: TOAST_ID,
      isAutoHide: true,
      autoHideDuration: 8000,
    });
  }, []);

  const offerCopy = useCallback(
    (text: string, messageKey: 'session.copy.offerCopy' | 'session.copy.offerCopyDesktop') => {
      // A tap on the toast is the gesture the browser asks for.
      const dismiss = latest.current.showToast({
        body: translate(messageKey),
        endContent: (
          <Button
            label={translate('session.copy.button')}
            variant="ghost"
            onClick={() => {
              dismiss();
              void writeTextWithFallback(text).then(ok => {
                if (ok) latest.current.onManualCopy?.(text);
                report(ok, false);
              });
            }}
          />
        ),
        uniqueID: TOAST_ID,
        isAutoHide: true,
        autoHideDuration: 8000,
      });
    },
    [report],
  );

  const onRemoteWrite = useCallback(
    (ok: boolean, text: string) => {
      const {isTerminal: terminal, hasKeyboard: keyboard} = latest.current;
      if (!terminal) {
        if (!ok && text.length > 0) {
          offerCopy(text, 'session.copy.offerCopyDesktop');
        }
        return;
      }
      if (ok) {
        report(true, true);
        return;
      }
      if (!keyboard) {
        offerCopy(text, 'session.copy.offerCopy');
      } else {
        report(false, true);
      }
    },
    [offerCopy, report],
  );

  const onCopyShortcut = useCallback(
    (ok: boolean) => {
      report(ok, false);
    },
    [report],
  );

  return {onRemoteWrite, onCopyShortcut};
}
