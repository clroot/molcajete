import {useState} from 'react';
import {Table, pixel, type TableColumn} from '@astryxdesign/core/Table';
import {Button} from '@astryxdesign/core/Button';
import {HStack} from '@astryxdesign/core/Stack';
import {Text} from '@astryxdesign/core/Text';
import {MoreMenu} from '@astryxdesign/core/MoreMenu';
import {StatusDot} from '@astryxdesign/core/StatusDot';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import {useToast} from '@astryxdesign/core/Toast';
import {PlusIcon} from '@heroicons/react/24/outline';
import {api, type User} from '../api';
import {useApiData} from '../useApiData';
import {useT} from '../i18n';
import PageFrame from '../shell/PageFrame';
import AsyncContent from '../shell/AsyncContent';
import ConfirmDeleteDialog from '../shell/ConfirmDeleteDialog';
import {CLOSED, CREATE, edit, type DrawerState} from '../shell/drawerState';
import UserDrawer from './UserDrawer';
import LockoutsDialog from './LockoutsDialog';
import RoleBadge from '../access/RoleBadge';
import {hasTwoStep} from '../auth/mfa';

export default function UsersPage({currentUser}: {currentUser: User}) {
  const t = useT();
  const users = useApiData(api.users);
  const [drawer, setDrawer] = useState<DrawerState>(CLOSED);
  const [deleting, setDeleting] = useState<User | null>(null);
  const [isShowingLockouts, setIsShowingLockouts] = useState(false);
  const showToast = useToast();
  const isCurrentUser = (u: User) => u.id === currentUser.id;

  const columns: TableColumn<User>[] = [
    {
      key: 'username',
      header: t('common.username'),
      renderCell: u => (
        <HStack gap={2} vAlign="center">
          <Text weight="medium">{u.username}</Text>
          {isCurrentUser(u) && <Text color="secondary">{t('common.youSuffix').trim()}</Text>}
        </HStack>
      ),
    },
    {
      key: 'effectiveRole',
      header: t('common.role'),
      width: pixel(180),
      // The role that applies, which a group may have raised.
      renderCell: u => <RoleBadge role={u.effectiveRole} />,
    },
    {
      key: 'disabled',
      header: t('common.status'),
      width: pixel(140),
      renderCell: u => {
        const status = u.disabled ? t('users.page.statusDisabled') : t('users.page.statusActive');
        return (
          <HStack gap={2} vAlign="center">
            <StatusDot variant={u.disabled ? 'neutral' : 'success'} label={status} />
            <Text>{status}</Text>
          </HStack>
        );
      },
    },
    {
      key: 'totpEnabled',
      header: t('nav.twoStep'),
      width: pixel(160),
      renderCell: u =>
        hasTwoStep(u) ? (
          <Text>{t('users.page.twoStepOn')}</Text>
        ) : (
          <Text color="secondary">{t('users.page.twoStepOff')}</Text>
        ),
    },
    {
      key: 'lastLoginAt',
      header: t('users.page.lastSignIn'),
      width: pixel(180),
      renderCell: u =>
        u.lastLoginAt ? (
          <Timestamp value={u.lastLoginAt} format="auto" />
        ) : (
          <Text color="secondary">{t('common.never')}</Text>
        ),
    },
    {
      key: 'actions',
      header: t('common.actions'),
      align: 'end',
      width: pixel(80),
      renderCell: u => (
        <HStack hAlign="end">
          <MoreMenu
            size="sm"
            label={t('common.optionsFor', {name: u.username})}
            items={[
              {label: t('common.edit'), onClick: () => setDrawer(edit(u.id))},
              // The server refuses to delete your own account.
              ...(isCurrentUser(u) ? [] : [{label: t('common.delete'), onClick: () => setDeleting(u)}]),
            ]}
          />
        </HStack>
      ),
    },
  ];

  return (
    <PageFrame
      title={t('users.page.title')}
      action={
        <HStack gap={3} vAlign="center" wrap="wrap">
          <Button label={t('users.page.lockoutsButton')} onClick={() => setIsShowingLockouts(true)} />
          <Button
            label={t('users.page.newUser')}
            variant="primary"
            icon={<PlusIcon width={16} height={16} />}
            onClick={() => setDrawer(CREATE)}
          />
        </HStack>
      }>
      <AsyncContent data={users} errorTitle={t('users.page.loadError')}>
        {list => <Table data={list} columns={columns} idKey="id" hasHover />}
      </AsyncContent>

      <UserDrawer
        state={drawer}
        currentUserId={currentUser.id}
        onClose={() => setDrawer(CLOSED)}
        onSaved={saved => {
          setDrawer(CLOSED);
          showToast({body: t('users.page.savedToast', {username: saved.username})});
          users.reload();
        }}
        onTwoStepChange={users.reload}
      />

      <LockoutsDialog isOpen={isShowingLockouts} onClose={() => setIsShowingLockouts(false)} />

      <ConfirmDeleteDialog
        target={deleting}
        title={u => t('users.page.deleteTitle', {username: u.username})}
        description={t('users.page.deleteDescription')}
        onDelete={u => api.deleteUser(u.id)}
        onClose={deleted => {
          if (deleted && deleting) {
            showToast({body: t('users.page.deletedToast', {username: deleting.username})});
            users.reload();
          }
          setDeleting(null);
        }}
      />
    </PageFrame>
  );
}
