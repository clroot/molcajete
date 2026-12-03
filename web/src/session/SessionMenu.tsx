import type {ReactNode} from 'react';
import {Drawer, DrawerHeader} from '@astryxdesign/core/Drawer';
import {Layout, LayoutContent, LayoutFooter} from '@astryxdesign/core/Layout';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {TextArea} from '@astryxdesign/core/TextArea';
import {Selector} from '@astryxdesign/core/Selector';
import {Switch} from '@astryxdesign/core/Switch';
import {Slider} from '@astryxdesign/core/Slider';
import {Button} from '@astryxdesign/core/Button';
import {Kbd} from '@astryxdesign/core/Kbd';
import {Text} from '@astryxdesign/core/Text';
import {Heading} from '@astryxdesign/core/Heading';
import {FolderIcon} from '@heroicons/react/24/outline';
import {useT} from '../i18n';
import {formatParts} from '../i18n/formatParts';
import {automaticScaleLabel, scaleOptionsWith} from './displayScale';
import {TEXT_SIZE, clampTextSize, type RemoteScale} from './displaySettings';
import type {ClipboardReadAccess} from './clipboardSync';
import {terminalKeys} from './terminal';
import type {Restrictions} from './useConnection';

export type ScaleMode = 'fit' | 'native';

/** How the remote desktop follows the window (RDP). */
export type RemoteDisplay = {
  scale: RemoteScale;
  resize: boolean;
  /** False when the server cannot change its display while connected. */
  canChange: boolean;
};

// macOS has no 한/영 key and switches input sources with Caps Lock.
const isMacPlatform = /mac/i.test(navigator.platform);

type Props = {
  isOpen: boolean;
  onOpenChange: (isOpen: boolean) => void;
  connectionName: string;
  /** Terminals copy and paste with shortcuts, shown under the clipboard. */
  isTerminal: boolean;
  /** False on a device used by finger: shortcuts are not shown there. */
  hasKeyboard: boolean;
  /** What the connection turns off. */
  restrictions: Restrictions;
  clipboard: string;
  onClipboardChange: (text: string) => void;
  clipboardSync: boolean;
  onClipboardSyncChange: (enabled: boolean) => void;
  clipboardReadAccess: ClipboardReadAccess;
  onRequestClipboardRead: () => void;
  scaleMode: ScaleMode;
  onScaleModeChange: (mode: ScaleMode) => void;
  /** `null` for protocols whose remote display the menu cannot change. */
  remoteDisplay: RemoteDisplay | null;
  onRemoteScaleChange: (scale: RemoteScale) => void;
  onResizeToWindowChange: (resize: boolean) => void;
  /** The text size of a terminal, in points; `null` for a desktop. */
  textSize: number | null;
  onTextSizeChange: (size: number) => void;
  /** Whether the session key bar shows; `null` when the session has none to show. */
  keyBar: boolean | null;
  onKeyBarChange: (shows: boolean) => void;
  /** Whether the whole screen goes as video; `null` when the session streams no video. */
  fullScreenVideo: boolean | null;
  onFullScreenVideoChange: (isFullScreen: boolean) => void;
  showStats: boolean;
  onShowStatsChange: (show: boolean) => void;
  /** `null` when the connection has no remote input method to compose with. */
  remoteComposition: boolean | null;
  onRemoteCompositionChange: (isRemote: boolean) => void;
  onCtrlAltDel: () => void;
  /** Reconnects with IronRDP's client; `null` when the connection does not allow it. */
  onSwitchClient: (() => void) | null;
  onDisconnect: () => void;
  /** Starting and stopping a recording, when the gateway knows the session. */
  recording?: ReactNode;
  /** Who joined and the share links, when the gateway knows the session. */
  sharing?: ReactNode;
  /** Opens the file panel; `null` when the connection shares no files. */
  onOpenFiles: (() => void) | null;
};

/**
 * Automatic clipboard sync toggle, browser permission status, manual
 * clipboard fallback, and terminal copy/paste shortcuts.
 */
function Clipboard({
  restrictions,
  isTerminal,
  hasKeyboard,
  keyBar,
  clipboard,
  onClipboardChange,
  clipboardSync,
  onClipboardSyncChange,
  clipboardReadAccess,
  onRequestClipboardRead,
}: Props) {
  const t = useT();
  const canCopy = !restrictions.disableCopy;
  // A read-only connection takes nothing from the browser, the clipboard
  // included.
  const canPaste = !restrictions.disablePaste && !restrictions.readOnly;
  if (!canCopy && !canPaste) {
    return <Text color="secondary">{t('session.menu.clipboardDisabled')}</Text>;
  }
  const syncDescription =
    canCopy && canPaste
      ? t('session.menu.clipboardSyncBoth')
      : canCopy
        ? t('session.menu.clipboardSyncCopyOnly')
        : t('session.menu.clipboardSyncPasteOnly');
  return (
    <VStack gap={4}>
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
      <TextArea
        label={t('session.menu.clipboard')}
        description={
          canCopy && canPaste
            ? t('session.menu.clipboardBoth')
            : canCopy
              ? t('session.menu.clipboardCopyOnly')
              : t('session.menu.clipboardPasteOnly')
        }
        value={clipboard}
        onChange={onClipboardChange}
        isReadOnly={!canPaste}
        rows={5}
        hasSpellCheck={false}
      />
      {isTerminal && !hasKeyboard && keyBar && canPaste && (
        <Text type="supporting" color="secondary">
          {t('session.menu.touchPasteHint')}
        </Text>
      )}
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

type FullScreenVideoSwitchProps = {value: boolean; onChange: (isFullScreen: boolean) => void};

/** Streams the whole screen as video instead of only the parts that move a lot. */
export function FullScreenVideoSwitch({value, onChange}: FullScreenVideoSwitchProps) {
  const t = useT();
  return (
    <Switch
      label={t('session.menu.fullScreenVideo')}
      description={t('session.menu.fullScreenVideoDescription')}
      value={value}
      onChange={onChange}
    />
  );
}

/** The Ctrl+Alt+Shift menu: files, clipboard, display, input, stats, recording, sharing and keys. */
export default function SessionMenu(props: Props) {
  const t = useT();
  const {isOpen, onOpenChange, connectionName, remoteDisplay} = props;
  const isDisplayFixed = remoteDisplay !== null && !remoteDisplay.canChange;
  const cannotChange = t('session.menu.cannotChangeDisplay');
  const scaleValue =
    remoteDisplay === null || remoteDisplay.scale === 'auto' ? 'auto' : String(remoteDisplay.scale);
  return (
    <Drawer isOpen={isOpen} onOpenChange={onOpenChange} label={t('session.menu.label')} width={360}>
      <Layout
        header={
          <DrawerHeader
            title={connectionName}
            subtitle={
              props.hasKeyboard ? (
                <HStack gap={1} vAlign="center">
                  <Text color="secondary">
                    {formatParts(t('session.menu.shortcutToClose'), {
                      key: <Kbd keys="ctrl+alt+shift" />,
                    })}
                  </Text>
                </HStack>
              ) : undefined
            }
            onOpenChange={onOpenChange}
          />
        }
        content={
          <LayoutContent>
            <VStack gap={5}>
              {props.onOpenFiles && (
                <Button
                  label={t('session.menu.files')}
                  icon={<FolderIcon width={16} height={16} />}
                  onClick={props.onOpenFiles}
                />
              )}
              <Clipboard {...props} />
              {props.textSize !== null && (
                <VStack gap={4}>
                  <Heading level={3}>{t('session.menu.terminalHeading')}</Heading>
                  <Slider
                    label={t('session.menu.textSize')}
                    description={t('session.menu.textSizeDescription')}
                    value={clampTextSize(props.textSize)}
                    onChange={(size: number | [number, number]) => props.onTextSizeChange(size as number)}
                    min={TEXT_SIZE.min}
                    max={TEXT_SIZE.max}
                    step={1}
                    valueDisplay="text"
                    formatValue={size => t('session.menu.textSizeUnit', {size})}
                    marks={[6, 9, 12, 15, 18].map(value => ({value}))}
                  />
                  {props.keyBar !== null && (
                    <Switch
                      label={t('session.menu.showTerminalKeys')}
                      description={t('session.menu.showTerminalKeysDescription')}
                      value={props.keyBar}
                      onChange={props.onKeyBarChange}
                    />
                  )}
                </VStack>
              )}
              {/* A terminal follows the window, so there is nothing to fit. */}
              {!props.isTerminal && (
                <VStack gap={4}>
                  <Heading level={3}>{t('session.menu.displayHeading')}</Heading>
                  {remoteDisplay && (
                    <>
                      <Selector
                        label={t('session.menu.remoteScale')}
                        description={t('session.menu.remoteScaleDescription')}
                        value={scaleValue}
                        onChange={value => {
                          if (value) props.onRemoteScaleChange(value === 'auto' ? 'auto' : Number(value));
                        }}
                        options={[
                          {value: 'auto', label: automaticScaleLabel(t)},
                          ...scaleOptionsWith(scaleValue),
                        ]}
                        isDisabled={isDisplayFixed}
                        disabledMessage={cannotChange}
                      />
                      <Switch
                        label={t('session.menu.resizeToWindow')}
                        description={t('session.menu.resizeToWindowDescription')}
                        value={remoteDisplay.resize}
                        onChange={props.onResizeToWindowChange}
                        isDisabled={isDisplayFixed}
                        disabledMessage={cannotChange}
                      />
                    </>
                  )}
                  <Selector
                    label={t('session.menu.fit')}
                    description={t('session.menu.fitDescription')}
                    value={props.scaleMode}
                    onChange={value => props.onScaleModeChange((value ?? 'fit') as ScaleMode)}
                    options={[
                      {value: 'fit', label: t('session.menu.fitWindow')},
                      {value: 'native', label: t('session.menu.fitNative')},
                    ]}
                  />
                  {props.fullScreenVideo !== null && (
                    <FullScreenVideoSwitch
                      value={props.fullScreenVideo}
                      onChange={props.onFullScreenVideoChange}
                    />
                  )}
                </VStack>
              )}
              {!props.isTerminal && props.keyBar !== null && (
                <Switch
                  label={t('session.menu.showKeyBar')}
                  description={t('session.menu.showKeyBarDescription')}
                  value={props.keyBar}
                  onChange={props.onKeyBarChange}
                />
              )}
              {props.remoteComposition !== null && (
                <Switch
                  label={t('session.menu.remoteComposition')}
                  description={
                    isMacPlatform
                      ? t('session.menu.remoteCompositionDescMac')
                      : t('session.menu.remoteCompositionDescOther')
                  }
                  value={props.remoteComposition}
                  onChange={props.onRemoteCompositionChange}
                />
              )}
              {props.onSwitchClient && (
                <VStack gap={2}>
                  <Button
                    label={t('session.menu.reconnectWithIronRdp')}
                    variant="secondary"
                    onClick={props.onSwitchClient}
                  />
                  <Text type="supporting" color="secondary">
                    {t('session.menu.reconnectWithIronRdpDescription')}
                  </Text>
                </VStack>
              )}
              <Switch
                label={t('session.menu.showStats')}
                value={props.showStats}
                onChange={props.onShowStatsChange}
              />
              {props.recording}
              {props.sharing}
            </VStack>
          </LayoutContent>
        }
        footer={
          <LayoutFooter>
            <HStack gap={2} hAlign="between">
              <Button
                label={t('session.menu.ctrlAltDel')}
                variant="secondary"
                onClick={props.onCtrlAltDel}
                isDisabled={props.restrictions.readOnly}
              />
              <Button
                label={t('session.menu.disconnect')}
                variant="destructive"
                onClick={props.onDisconnect}
              />
            </HStack>
          </LayoutFooter>
        }
      />
    </Drawer>
  );
}
