import * as stylex from '@stylexjs/stylex';
import {List, ListItem} from '@astryxdesign/core/List';
import {VStack} from '@astryxdesign/core/Stack';
import {Card} from '@astryxdesign/core/Card';
import {Text} from '@astryxdesign/core/Text';
import {Icon} from '@astryxdesign/core/Icon';
import {IconButton} from '@astryxdesign/core/IconButton';
import {ProgressBar} from '@astryxdesign/core/ProgressBar';
import {ArrowDownTrayIcon, ArrowUpTrayIcon, XMarkIcon} from '@heroicons/react/24/outline';
import {useT} from '../i18n';
import type {Transfer} from './client';
import {transferStatus} from './files';

const styles = stylex.create({
  bottomRight: {
    position: 'fixed',
    bottom: 8,
    right: 8,
    width: 'min(360px, calc(100vw - 16px))',
  },
});

type Props = {
  transfers: Transfer[];
  onCancel: (id: string) => void;
};

/** Uploads and downloads with their progress; active ones can be cancelled. */
export default function TransferList({transfers, onCancel}: Props) {
  const t = useT();
  return (
    <List density="compact" edge="flush">
      {transfers.map(item => (
        <ListItem
          key={item.id}
          itemKey={item.id}
          startContent={
            <Icon
              icon={item.direction === 'upload' ? ArrowUpTrayIcon : ArrowDownTrayIcon}
              color="secondary"
              size="sm"
            />
          }
          label={item.name}
          description={
            <VStack gap={1}>
              <Text type="supporting" color="secondary">
                {transferStatus(item, t)}
              </Text>
              {item.state === 'active' && (
                <ProgressBar
                  label={t('session.files.transferProgress', {name: item.name})}
                  isLabelHidden
                  value={item.bytes}
                  max={item.total ?? 1}
                  isIndeterminate={item.total === null}
                />
              )}
            </VStack>
          }
          endContent={
            item.state === 'active' && (
              <IconButton
                label={t('session.files.cancelTransfer', {name: item.name})}
                tooltip={t('common.cancel')}
                variant="ghost"
                size="sm"
                icon={<XMarkIcon width={16} height={16} />}
                onClick={() => onCancel(item.id)}
              />
            )
          }
        />
      ))}
    </List>
  );
}

/** Transfers still running, over the session while the file panel is closed. */
export function ActiveTransfers({transfers, onCancel}: Props) {
  const active = transfers.filter(t => t.state === 'active');
  if (active.length === 0) return null;
  return (
    <Card padding={2} elevation="med" xstyle={styles.bottomRight}>
      <TransferList transfers={active} onCancel={onCancel} />
    </Card>
  );
}
