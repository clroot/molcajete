// Table columns shared by the manager's and the user's connection trees.
import type {ReactNode} from 'react';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Badge} from '@astryxdesign/core/Badge';
import {Icon} from '@astryxdesign/core/Icon';
import {Link} from '@astryxdesign/core/Link';
import {Text} from '@astryxdesign/core/Text';
import {proportional, type TableColumn} from '@astryxdesign/core/Table';
import {FolderIcon} from '@heroicons/react/24/outline';
import type {ConnectionSummary, PluginProtocol} from '../api';
import {getLocale, type Locale, type TranslateFn} from '../i18n';
import {href} from '../route';
import {unlockAudio} from '../session/audio';
import {protocolLabel} from './protocols';
import type {TreeRow} from './tree';

type Column = TableColumn<TreeRow>;

function target(c: ConnectionSummary) {
  if (!c.hostname) return null;
  return c.port ? `${c.hostname}:${c.port}` : c.hostname;
}

/** A column that shows something for connections only. */
function connectionCell(render: (c: ConnectionSummary) => ReactNode) {
  return (row: TreeRow) => (row.kind === 'connection' ? render(row.connection) : null);
}

export const rowLabel = (row: TreeRow) => (row.kind === 'folder' ? row.folder.name : row.connection.name);

export function createConnectionColumns(
  t: TranslateFn,
  plugins: readonly PluginProtocol[] = [],
  locale: Locale = getLocale(),
): {
  nameColumn: Column;
  protocolColumn: Column;
  targetColumn: Column;
  viaColumn: Column;
} {
  return {
    nameColumn: {
      key: 'name',
      header: t('common.name'),
      // Wider than the others: it carries the folder indent.
      width: proportional(2, {minWidth: 240}),
      renderCell: row =>
        row.kind === 'folder' ? (
          <HStack gap={2} vAlign="center">
            <Icon icon={FolderIcon} color="secondary" size="sm" />
            <Text weight="medium">{row.folder.name}</Text>
          </HStack>
        ) : (
          <VStack gap={0.5}>
            <Link href={href.session(row.connection.id)} onClick={unlockAudio} weight="medium">
              {row.connection.name}
            </Link>
            <Text type="supporting" color="secondary">
              {row.connection.id}
            </Text>
          </VStack>
        ),
    },
    protocolColumn: {
      key: 'protocol',
      header: t('connections.columns.protocol'),
      renderCell: connectionCell(c => <Badge label={protocolLabel(c.protocol, plugins, locale)} />),
    },
    targetColumn: {
      key: 'hostname',
      header: t('connections.columns.target'),
      renderCell: connectionCell(c => {
        const value = target(c);
        return value ? (
          <Text>{value}</Text>
        ) : (
          <Text color="secondary">{t('connections.columns.notSet')}</Text>
        );
      }),
    },
    viaColumn: {
      key: 'guacdHost',
      header: t('connections.columns.via'),
      renderCell: connectionCell(c => {
        if (c.pluginId) {
          const pluginName = plugins.find(p => p.pluginId === c.pluginId)?.pluginName ?? c.pluginId;
          return <Text color="secondary">{pluginName}</Text>;
        }
        return (
          <Text color="secondary">
            {/* Without a port the gateway uses its own [guacd] port. */}
            {c.guacdHost
              ? [c.guacdHost, c.guacdPort].filter(Boolean).join(':')
              : t('connections.columns.defaultGuacd')}
          </Text>
        );
      }),
    },
  };
}
