import {VStack} from '@astryxdesign/core/Stack';
import {MultiSelector} from '@astryxdesign/core/MultiSelector';
import {Heading} from '@astryxdesign/core/Heading';
import {Text} from '@astryxdesign/core/Text';
import type {ConnectionSummary, Folder, Grants} from '../api';
import {useI18n} from '../i18n';
import {protocolLabel} from '../connections/protocols';
import {folderOptions, folderPath} from '../connections/tree';

type Props = {
  description: string;
  grants: Grants;
  folders: Folder[];
  connections: ConnectionSummary[];
  onChange: (grants: Grants) => void;
};

/** Folders and connections granted directly to a user or a group. */
export default function GrantFields({description, grants, folders, connections, onChange}: Props) {
  const {locale, t} = useI18n();
  const connectionOptions = connections.map(c => ({
    value: c.id,
    label: c.parentId ? `${folderPath(folders, c.parentId)} / ${c.name}` : c.name,
    description: [protocolLabel(c.protocol), c.hostname].filter(Boolean).join(' · '),
  }));
  return (
    <VStack gap={4}>
      <VStack gap={1}>
        <Heading level={3}>{t('access.heading')}</Heading>
        <Text color="secondary">{description}</Text>
      </VStack>
      <MultiSelector
        label={t('access.folders')}
        description={t('access.foldersDescription')}
        value={grants.folders}
        onChange={ids => onChange({...grants, folders: ids})}
        options={folderOptions(folders)}
        triggerDisplay="badges"
        placeholder={t('access.noFolders')}
        hasSearch
        searchPlaceholder={t('access.searchFolders')}
        emptyText={t('access.noFoldersYet')}
      />
      <MultiSelector
        label={t('access.connections')}
        value={grants.connections}
        onChange={ids => onChange({...grants, connections: ids})}
        options={connectionOptions.sort((a, b) => a.label.localeCompare(b.label, locale))}
        triggerDisplay="badges"
        placeholder={t('access.noConnections')}
        hasSearch
        searchPlaceholder={t('access.searchConnections')}
        emptyText={t('access.noConnectionsYet')}
      />
    </VStack>
  );
}
