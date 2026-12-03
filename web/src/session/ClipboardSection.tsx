import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Switch} from '@astryxdesign/core/Switch';
import {Button} from '@astryxdesign/core/Button';
import {Collapsible} from '@astryxdesign/core/Collapsible';
import {TextArea} from '@astryxdesign/core/TextArea';
import {Heading} from '@astryxdesign/core/Heading';
import {Text} from '@astryxdesign/core/Text';
import {Kbd} from '@astryxdesign/core/Kbd';
import {useT} from '../i18n';
import {formatParts} from '../i18n/formatParts';
import type {ClipboardReadAccess} from './clipboardSync';
import {shouldExpandManualClipboard} from './menuState';
import {terminalKeys} from './terminal';

type Props = {
  canCopy: boolean;
  canPaste: boolean;
  isTerminal: boolean;
  hasKeyboard: boolean;
  keyBar: boolean | null;
  clipboard: string;
  onClipboardChange: (text: string) => void;
  clipboardSync: boolean;
  onClipboardSyncChange: (enabled: boolean) => void;
  clipboardReadAccess: ClipboardReadAccess;
  onRequestClipboardRead: () => void;
  manualDescription?: string;
};

/**
 * Automatic clipboard sync toggle, browser permission status, collapsible manual
 * clipboard fallback, and terminal copy/paste shortcuts.
 */
export default function ClipboardSection({
  canCopy,
  canPaste,
  isTerminal,
  hasKeyboard,
  keyBar,
  clipboard,
  onClipboardChange,
  clipboardSync,
  onClipboardSyncChange,
  clipboardReadAccess,
  onRequestClipboardRead,
  manualDescription,
}: Props) {
  const t = useT();

  if (!canCopy && !canPaste) {
    return (
      <VStack gap={4}>
        <Heading level={3}>{t('session.menu.clipboard')}</Heading>
        <Text color="secondary">{t('session.menu.clipboardDisabled')}</Text>
      </VStack>
    );
  }

  const syncDescription =
    canCopy && canPaste
      ? t('session.menu.clipboardSyncBoth')
      : canCopy
        ? t('session.menu.clipboardSyncCopyOnly')
        : t('session.menu.clipboardSyncPasteOnly');

  const manualTextDescription =
    manualDescription ??
    (canCopy && canPaste
      ? t('session.menu.clipboardBoth')
      : canCopy
        ? t('session.menu.clipboardCopyOnly')
        : t('session.menu.clipboardPasteOnly'));

  const needsManual = shouldExpandManualClipboard({
    clipboardSync,
    canPaste,
    clipboardReadAccess,
    isTerminal,
  });

  return (
    <VStack gap={4}>
      <Heading level={3}>{t('session.menu.clipboard')}</Heading>
      <Switch
        label={t('session.menu.clipboardSync')}
        description={syncDescription}
        value={clipboardSync}
        onChange={onClipboardSyncChange}
      />
      {clipboardSync && canPaste && clipboardReadAccess === 'prompt' && (
        <VStack gap={2}>
          <Text type="supporting" color="secondary">
            {t('session.menu.clipboardPermissionPrompt')}
          </Text>
          <Button
            label={t('session.menu.clipboardAllow')}
            variant="secondary"
            onClick={onRequestClipboardRead}
          />
        </VStack>
      )}
      {clipboardSync && canPaste && clipboardReadAccess === 'denied' && (
        <Text type="supporting" color="secondary">
          {t('session.menu.clipboardPermissionDenied')}
        </Text>
      )}
      {clipboardSync && canPaste && clipboardReadAccess === 'unsupported' && !isTerminal && (
        <Text type="supporting" color="secondary">
          {t('session.menu.clipboardAutoPasteUnsupported')}
        </Text>
      )}
      <Collapsible
        key={needsManual ? 'open' : 'closed'}
        defaultIsOpen={needsManual}
        trigger={<Text weight="medium">{t('session.menu.manualClipboard')}</Text>}>
        <VStack gap={3} paddingBlockStart={3}>
          <TextArea
            label={t('session.menu.clipboard')}
            isLabelHidden
            description={manualTextDescription}
            value={clipboard}
            onChange={onClipboardChange}
            isReadOnly={!canPaste}
            rows={4}
            hasSpellCheck={false}
          />
          {isTerminal && !hasKeyboard && keyBar && canPaste && (
            <Text type="supporting" color="secondary">
              {t('session.menu.touchPasteHint')}
            </Text>
          )}
        </VStack>
      </Collapsible>
      {isTerminal && hasKeyboard && (canCopy || canPaste) && (
        <VStack gap={2}>
          {canCopy && (
            <HStack gap={2} vAlign="center">
              <Text color="secondary">
                {formatParts(t('session.menu.terminalCopyShortcut'), {
                  key: <Kbd keys={terminalKeys.copy} />,
                })}
              </Text>
            </HStack>
          )}
          {canPaste && (
            <HStack gap={2} vAlign="center">
              <Text color="secondary">
                {formatParts(t('session.menu.terminalPasteShortcut'), {
                  key: <Kbd keys={terminalKeys.paste} />,
                })}
              </Text>
            </HStack>
          )}
        </VStack>
      )}
    </VStack>
  );
}
