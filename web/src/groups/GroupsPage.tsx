import {useState} from 'react';
import {Table, pixel, type TableColumn} from '@astryxdesign/core/Table';
import {Button} from '@astryxdesign/core/Button';
import {HStack} from '@astryxdesign/core/Stack';
import {Text} from '@astryxdesign/core/Text';
import {MoreMenu} from '@astryxdesign/core/MoreMenu';
import {EmptyState} from '@astryxdesign/core/EmptyState';
import {useToast} from '@astryxdesign/core/Toast';
import {PlusIcon, UserGroupIcon} from '@heroicons/react/24/outline';
import {api, type Group} from '../api';
import {useApiData} from '../useApiData';
import {useT} from '../i18n';
import PageFrame from '../shell/PageFrame';
import AsyncContent from '../shell/AsyncContent';
import ConfirmDeleteDialog from '../shell/ConfirmDeleteDialog';
import {CLOSED, CREATE, edit, type DrawerState} from '../shell/drawerState';
import RoleBadge from '../access/RoleBadge';
import GroupDrawer from './GroupDrawer';

const NoGroupsIcon = () => <UserGroupIcon width={32} height={32} />;

export default function GroupsPage() {
  const t = useT();
  const groups = useApiData(api.groups);
  const [drawer, setDrawer] = useState<DrawerState>(CLOSED);
  const [deleting, setDeleting] = useState<Group | null>(null);
  const showToast = useToast();

  const columns: TableColumn<Group>[] = [
    {key: 'name', header: t('common.name'), renderCell: g => <Text weight="medium">{g.name}</Text>},
    {
      key: 'role',
      header: t('common.role'),
      width: pixel(180),
      renderCell: g => <RoleBadge role={g.role} />,
    },
    {
      key: 'memberCount',
      header: t('groups.page.members'),
      width: pixel(120),
      renderCell: g => <Text>{g.memberCount}</Text>,
    },
    {
      key: 'mfaRequired',
      header: t('nav.twoStep'),
      width: pixel(160),
      renderCell: g =>
        g.mfaRequired ? (
          <Text>{t('groups.page.required')}</Text>
        ) : (
          <Text color="secondary">{t('groups.page.optional')}</Text>
        ),
    },
    {
      key: 'actions',
      header: t('common.actions'),
      align: 'end',
      width: pixel(80),
      renderCell: g => (
        <HStack hAlign="end">
          <MoreMenu
            size="sm"
            label={t('common.optionsFor', {name: g.name})}
            items={[
              {label: t('common.edit'), onClick: () => setDrawer(edit(g.id))},
              {label: t('common.delete'), onClick: () => setDeleting(g)},
            ]}
          />
        </HStack>
      ),
    },
  ];

  const newGroupButton = (
    <Button
      label={t('groups.page.newGroup')}
      variant="primary"
      icon={<PlusIcon width={16} height={16} />}
      onClick={() => setDrawer(CREATE)}
    />
  );
  const hasGroups = groups.status === 'ready' && groups.data.length > 0;

  return (
    <PageFrame title={t('groups.page.title')} action={hasGroups ? newGroupButton : undefined}>
      <AsyncContent data={groups} errorTitle={t('groups.page.loadError')}>
        {list => (
          <Table
            data={list}
            columns={columns}
            idKey="id"
            hasHover
            emptyState={
              <EmptyState
                icon={<NoGroupsIcon />}
                title={t('groups.page.emptyTitle')}
                description={t('groups.page.emptyDescription')}
                actions={newGroupButton}
              />
            }
          />
        )}
      </AsyncContent>

      <GroupDrawer
        state={drawer}
        onClose={() => setDrawer(CLOSED)}
        onSaved={saved => {
          setDrawer(CLOSED);
          showToast({body: t('groups.page.savedToast', {name: saved.name})});
          groups.reload();
        }}
      />

      <ConfirmDeleteDialog
        target={deleting}
        title={g => t('groups.page.deleteTitle', {name: g.name})}
        description={t('groups.page.deleteDescription')}
        onDelete={g => api.deleteGroup(g.id)}
        onClose={deleted => {
          if (deleted && deleting) {
            showToast({body: t('groups.page.deletedToast', {name: deleting.name})});
            groups.reload();
          }
          setDeleting(null);
        }}
      />
    </PageFrame>
  );
}
