import {useState} from 'react';
import {pixel, type TableColumn} from '@astryxdesign/core/Table';
import {Button} from '@astryxdesign/core/Button';
import {HStack} from '@astryxdesign/core/Stack';
import {MoreMenu} from '@astryxdesign/core/MoreMenu';
import {EmptyState} from '@astryxdesign/core/EmptyState';
import {useToast} from '@astryxdesign/core/Toast';
import {ComputerDesktopIcon, FolderPlusIcon, PlusIcon} from '@heroicons/react/24/outline';
import {
  api,
  canManageConnections,
  type ConnectionSummary,
  type Folder,
  type PluginProtocol,
  type User,
} from '../api';
import {href} from '../route';
import {useI18n, type TranslateFn} from '../i18n';
import {unlockAudio} from '../session/audio';
import {useApiData} from '../useApiData';
import PageFrame from '../shell/PageFrame';
import AsyncContent from '../shell/AsyncContent';
import ConfirmDeleteDialog from '../shell/ConfirmDeleteDialog';
import {CLOSED, CREATE, edit, type DrawerState} from '../shell/drawerState';
import ConnectionDrawer from './ConnectionDrawer';
import ConnectionTree from './ConnectionTree';
import FolderDialog, {type FolderDialogState} from './FolderDialog';
import MoveDialog, {type MoveTarget} from './MoveDialog';
import AccessDialog, {type AccessTarget} from './AccessDialog';
import {createConnectionColumns, rowLabel} from './columns';
import {folderPath, type TreeRow} from './tree';

const NoConnectionsIcon = () => <ComputerDesktopIcon width={32} height={32} />;

type Listing = {folders: Folder[]; connections: ConnectionSummary[]; plugins: PluginProtocol[]};

async function loadListing(): Promise<Listing> {
  const [folders, connections, plugins] = await Promise.all([
    api.folders(),
    api.connections(),
    api.protocols().catch(() => [] as PluginProtocol[]),
  ]);
  return {folders, connections, plugins};
}

export default function ConnectionsPage({user}: {user: User}) {
  return canManageConnections(user) ? <ManageConnectionsPage /> : <MyConnectionsPage />;
}

const connectButton = (c: ConnectionSummary, t: TranslateFn) => (
  <Button label={t('connections.page.connect')} size="sm" href={href.session(c.id)} onClick={unlockAudio} />
);

/** A user's view: the connections granted to them, in their folders. */
function MyConnectionsPage() {
  const {locale, t} = useI18n();
  const listing = useApiData(loadListing);
  const plugins = listing.status === 'ready' ? listing.data.plugins : [];
  const {nameColumn, protocolColumn, targetColumn} = createConnectionColumns(t, plugins, locale);
  const columns: TableColumn<TreeRow>[] = [
    nameColumn,
    protocolColumn,
    targetColumn,
    {
      key: 'actions',
      header: t('common.actions'),
      align: 'end',
      width: pixel(120),
      renderCell: row => (row.kind === 'connection' ? connectButton(row.connection, t) : null),
    },
  ];

  return (
    <PageFrame title={t('connections.page.title')}>
      <AsyncContent data={listing} errorTitle={t('connections.page.loadError')}>
        {({folders, connections}) => (
          <ConnectionTree
            folders={folders}
            connections={connections}
            columns={columns}
            emptyState={
              <EmptyState
                icon={<NoConnectionsIcon />}
                title={t('connections.page.userEmptyTitle')}
                description={t('connections.page.userEmptyDescription')}
              />
            }
          />
        )}
      </AsyncContent>
    </PageFrame>
  );
}

/**
 * A connection manager's or administrator's view: every folder and
 * connection, with create, edit, move, access and delete.
 */
function ManageConnectionsPage() {
  const {locale, t} = useI18n();
  const listing = useApiData(loadListing);
  const folders = listing.status === 'ready' ? listing.data.folders : [];
  const plugins = listing.status === 'ready' ? listing.data.plugins : [];
  const [drawer, setDrawer] = useState<DrawerState>(CLOSED);
  const [newConnectionFolder, setNewConnectionFolder] = useState<string | null>(null);
  const [folderDialog, setFolderDialog] = useState<FolderDialogState | null>(null);
  const [moving, setMoving] = useState<MoveTarget | null>(null);
  const [granting, setGranting] = useState<AccessTarget | null>(null);
  const [deleting, setDeleting] = useState<TreeRow | null>(null);
  const showToast = useToast();

  const createConnectionIn = (folderId: string | null) => {
    setNewConnectionFolder(folderId);
    setDrawer(CREATE);
  };

  const rowMenu = (row: TreeRow) => {
    if (row.kind === 'connection') {
      const c = row.connection;
      return [
        {label: t('common.edit'), onClick: () => setDrawer(edit(c.id))},
        {
          label: t('connections.page.moveToMenu'),
          onClick: () => setMoving({kind: 'connection', id: c.id, name: c.name, parentId: c.parentId}),
        },
        {
          label: t('connections.page.accessMenu'),
          onClick: () => setGranting({kind: 'connection', id: c.id, name: c.name}),
        },
        {label: t('common.delete'), onClick: () => setDeleting(row)},
      ];
    }
    const f = row.folder;
    return [
      {label: t('connections.page.newConnectionHere'), onClick: () => createConnectionIn(f.id)},
      {
        label: t('connections.page.newFolderHere'),
        onClick: () =>
          setFolderDialog({mode: 'create', parentId: f.id, parentName: folderPath(folders, f.id)}),
      },
      {label: t('connections.page.renameMenu'), onClick: () => setFolderDialog({mode: 'rename', folder: f})},
      {
        label: t('connections.page.moveToMenu'),
        onClick: () => setMoving({kind: 'folder', id: f.id, name: f.name, parentId: f.parentId}),
      },
      {
        label: t('connections.page.accessMenu'),
        onClick: () => setGranting({kind: 'folder', id: f.id, name: f.name}),
      },
      {label: t('common.delete'), onClick: () => setDeleting(row)},
    ];
  };

  const {nameColumn, protocolColumn, targetColumn, viaColumn} = createConnectionColumns(t, plugins, locale);
  const columns: TableColumn<TreeRow>[] = [
    nameColumn,
    protocolColumn,
    targetColumn,
    viaColumn,
    {
      key: 'actions',
      header: t('common.actions'),
      align: 'end',
      width: pixel(160),
      renderCell: row => (
        <HStack gap={1} hAlign="end" vAlign="center">
          {row.kind === 'connection' && connectButton(row.connection, t)}
          <MoreMenu size="sm" label={t('common.optionsFor', {name: rowLabel(row)})} items={rowMenu(row)} />
        </HStack>
      ),
    },
  ];

  const newConnectionButton = (
    <Button
      label={t('connections.page.newConnection')}
      variant="primary"
      icon={<PlusIcon width={16} height={16} />}
      onClick={() => createConnectionIn(null)}
    />
  );
  const actions = (
    <HStack gap={2} wrap="wrap">
      <Button
        label={t('connections.page.newFolder')}
        variant="secondary"
        icon={<FolderPlusIcon width={16} height={16} />}
        onClick={() => setFolderDialog({mode: 'create', parentId: null})}
      />
      {newConnectionButton}
    </HStack>
  );
  const isEmpty = listing.status === 'ready' && listing.data.connections.length === 0 && folders.length === 0;

  return (
    <PageFrame
      title={t('connections.page.title')}
      action={listing.status === 'ready' && !isEmpty ? actions : undefined}>
      <AsyncContent data={listing} errorTitle={t('connections.page.loadError')}>
        {({connections}) => (
          <ConnectionTree
            folders={folders}
            connections={connections}
            columns={columns}
            emptyState={
              <EmptyState
                icon={<NoConnectionsIcon />}
                title={t('connections.page.userEmptyTitle')}
                description={t('connections.page.managerEmptyDescription')}
                actions={actions}
              />
            }
          />
        )}
      </AsyncContent>

      <ConnectionDrawer
        state={drawer}
        folders={folders}
        plugins={plugins}
        newConnectionFolder={newConnectionFolder}
        onClose={() => setDrawer(CLOSED)}
        onSaved={saved => {
          setDrawer(CLOSED);
          showToast({body: t('connections.page.savedToast', {name: saved.name})});
          listing.reload();
        }}
      />

      {folderDialog && (
        <FolderDialog
          key={folderDialog.mode === 'rename' ? folderDialog.folder.id : `new:${folderDialog.parentId}`}
          state={folderDialog}
          onClose={() => setFolderDialog(null)}
          onSaved={folder => {
            setFolderDialog(null);
            showToast({body: t('connections.page.savedToast', {name: folder.name})});
            listing.reload();
          }}
        />
      )}

      {moving && (
        <MoveDialog
          key={`${moving.kind}:${moving.id}`}
          target={moving}
          folders={folders}
          onClose={() => setMoving(null)}
          onMoved={(target, folderName) => {
            setMoving(null);
            showToast({body: t('connections.page.movedToast', {name: target.name, folder: folderName})});
            listing.reload();
          }}
        />
      )}

      {granting && (
        <AccessDialog
          key={`${granting.kind}:${granting.id}`}
          target={granting}
          onClose={() => setGranting(null)}
          onSaved={target => {
            setGranting(null);
            showToast({body: t('connections.page.savedAccessToast', {name: target.name})});
          }}
        />
      )}

      <ConfirmDeleteDialog
        target={deleting}
        title={row => t('connections.page.deleteTitle', {name: rowLabel(row)})}
        description={
          deleting?.kind === 'folder'
            ? t('connections.page.deleteFolderDescription')
            : t('connections.page.deleteConnectionDescription')
        }
        onDelete={row =>
          row.kind === 'folder' ? api.deleteFolder(row.folder.id) : api.deleteConnection(row.connection.id)
        }
        onClose={deleted => {
          if (deleted && deleting) {
            showToast({body: t('connections.page.deletedToast', {name: rowLabel(deleting)})});
            listing.reload();
          }
          setDeleting(null);
        }}
      />
    </PageFrame>
  );
}
