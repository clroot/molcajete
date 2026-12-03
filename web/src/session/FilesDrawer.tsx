import {useCallback, useEffect, useState} from 'react';
import {Drawer, DrawerHeader} from '@astryxdesign/core/Drawer';
import {Layout, LayoutContent} from '@astryxdesign/core/Layout';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {List, ListItem} from '@astryxdesign/core/List';
import {Breadcrumbs, BreadcrumbItem} from '@astryxdesign/core/Breadcrumbs';
import {Banner} from '@astryxdesign/core/Banner';
import {EmptyState} from '@astryxdesign/core/EmptyState';
import {FileInput} from '@astryxdesign/core/FileInput';
import {Heading} from '@astryxdesign/core/Heading';
import {Icon} from '@astryxdesign/core/Icon';
import {IconButton} from '@astryxdesign/core/IconButton';
import {Selector} from '@astryxdesign/core/Selector';
import {Spinner} from '@astryxdesign/core/Spinner';
import {AlertDialog} from '@astryxdesign/core/AlertDialog';
import {ArrowDownTrayIcon, ArrowPathIcon, DocumentIcon, FolderIcon} from '@heroicons/react/24/outline';
import {useT} from '../i18n';
import type {FileEntry, Filesystem, MolcajeteSession, Transfer} from './client';
import {
  MEMORY_DOWNLOAD_WARNING,
  downloadsStream,
  formatBytes,
  joinPath,
  parentPath,
  pathTrail,
} from './files';
import TransferList from './TransferList';
import {useApiData, type ApiData} from '../useApiData';

type Listing = ApiData<FileEntry[]>;

type Props = {
  isOpen: boolean;
  onOpenChange: (isOpen: boolean) => void;
  filesystems: Filesystem[];
  transfers: Transfer[];
  client: () => MolcajeteSession | null;
};

/** Browses the session's filesystems, uploads into the folder shown and downloads files. */
export default function FilesDrawer({isOpen, onOpenChange, filesystems, transfers, client}: Props) {
  const t = useT();
  return (
    <Drawer isOpen={isOpen} onOpenChange={onOpenChange} label={t('session.files.title')} width={440}>
      {/* Mounted while open, so that a folder is listed when the panel opens. */}
      {isOpen && (
        <FilesPanel
          onOpenChange={onOpenChange}
          filesystems={filesystems}
          transfers={transfers}
          client={client}
        />
      )}
    </Drawer>
  );
}

function FilesPanel({onOpenChange, filesystems, transfers, client}: Omit<Props, 'isOpen'>) {
  const t = useT();
  const [object, setObject] = useState<number | null>(null);
  const filesystem = filesystems.find(f => f.object === object) ?? filesystems[0] ?? null;
  const [path, setPath] = useState('/');
  const [largeDownload, setLargeDownload] = useState<FileEntry | null>(null);

  const fetchListing = useCallback(async () => {
    const session = client();
    if (!session || !filesystem) return [];
    return session.list(filesystem.object, path);
  }, [client, filesystem, path]);
  const listing = useApiData(fetchListing);
  const load = listing.reload;

  // Show what finished uploading into this folder.
  const uploadedHere = transfers.filter(
    item => item.direction === 'upload' && item.state === 'done' && parentPath(item.path) === path,
  ).length;
  useEffect(() => {
    if (uploadedHere > 0) load();
  }, [uploadedHere, load]);

  const startDownload = (entry: FileEntry) => {
    if (!filesystem) return;
    void client()?.download(filesystem.object, entry.path, {name: entry.name, size: entry.size});
  };
  const download = (entry: FileEntry) => {
    if (!downloadsStream() && (entry.size ?? 0) > MEMORY_DOWNLOAD_WARNING) setLargeDownload(entry);
    else startDownload(entry);
  };
  const upload = (files: File | File[] | null) => {
    const session = client();
    if (!session || !filesystem || !files) return;
    for (const file of Array.isArray(files) ? files : [files]) {
      session.upload(file, {object: filesystem.object, path: joinPath(path, file.name)});
    }
  };

  return (
    <>
      <Layout
        header={
          <DrawerHeader
            title={t('session.files.title')}
            endContent={
              filesystem && (
                <IconButton
                  label={t('session.files.refresh')}
                  tooltip={t('session.files.refresh')}
                  variant="ghost"
                  icon={<ArrowPathIcon width={16} height={16} />}
                  onClick={load}
                />
              )
            }
            onOpenChange={onOpenChange}
          />
        }
        content={
          <LayoutContent>
            {!filesystem ? (
              <EmptyState
                title={t('session.files.noFilesTitle')}
                description={t('session.files.noFilesDescription')}
              />
            ) : (
              <VStack gap={5}>
                {filesystems.length > 1 && (
                  <Selector
                    label={t('session.files.location')}
                    value={String(filesystem.object)}
                    onChange={value => {
                      setObject(Number(value));
                      setPath('/');
                    }}
                    options={filesystems.map(f => ({value: String(f.object), label: f.name}))}
                  />
                )}
                <Breadcrumbs label={t('session.files.folderBreadcrumbs')}>
                  <BreadcrumbItem onClick={() => setPath('/')} isCurrent={path === '/'}>
                    {filesystem.name}
                  </BreadcrumbItem>
                  {pathTrail(path).map(step => (
                    <BreadcrumbItem
                      key={step.path}
                      onClick={() => setPath(step.path)}
                      isCurrent={step.path === path}>
                      {step.name}
                    </BreadcrumbItem>
                  ))}
                </Breadcrumbs>
                {filesystem.canUpload && (
                  <FileInput
                    label={t('session.files.uploadPlaceholder')}
                    isLabelHidden
                    placeholder={t('session.files.uploadPlaceholder')}
                    isMultiple
                    value={null}
                    onChange={upload}
                  />
                )}
                <FolderContents
                  listing={listing}
                  canDownload={filesystem.canDownload}
                  onOpen={entry => setPath(entry.path)}
                  onDownload={download}
                />
                {transfers.length > 0 && (
                  <VStack gap={2}>
                    <Heading level={3}>{t('session.files.transfersHeading')}</Heading>
                    <TransferList transfers={transfers} onCancel={id => client()?.cancel_transfer(id)} />
                  </VStack>
                )}
              </VStack>
            )}
          </LayoutContent>
        }
      />
      <AlertDialog
        isOpen={largeDownload !== null}
        onOpenChange={open => !open && setLargeDownload(null)}
        title={t('session.files.largeDownloadTitle')}
        description={t('session.files.largeDownloadDescription', {
          size: formatBytes(largeDownload?.size ?? 0),
        })}
        actionLabel={t('session.files.largeDownloadAction')}
        actionVariant="primary"
        onAction={() => {
          if (largeDownload) startDownload(largeDownload);
          setLargeDownload(null);
        }}
      />
    </>
  );
}

type FolderProps = {
  listing: Listing;
  canDownload: boolean;
  onOpen: (entry: FileEntry) => void;
  onDownload: (entry: FileEntry) => void;
};

function FolderContents({listing, canDownload, onOpen, onDownload}: FolderProps) {
  const t = useT();
  if (listing.status === 'loading') {
    return (
      <HStack hAlign="center" paddingBlock={4}>
        <Spinner aria-label={t('session.files.loadingFolder')} />
      </HStack>
    );
  }
  if (listing.status === 'error') {
    return <Banner status="error" title={t('session.files.folderLoadError')} description={listing.message} />;
  }
  if (listing.data.length === 0) {
    return <EmptyState title={t('session.files.emptyFolder')} />;
  }
  return (
    <List density="compact" hasDividers edge="flush">
      {listing.data.map(entry =>
        entry.type === 'directory' ? (
          <ListItem
            key={entry.path}
            itemKey={entry.path}
            startContent={<Icon icon={FolderIcon} color="secondary" size="sm" />}
            label={entry.name}
            onClick={() => onOpen(entry)}
          />
        ) : (
          <ListItem
            key={entry.path}
            itemKey={entry.path}
            startContent={<Icon icon={DocumentIcon} color="secondary" size="sm" />}
            label={entry.name}
            description={entry.size === null ? undefined : formatBytes(entry.size)}
            endContent={
              canDownload && (
                <IconButton
                  label={t('session.files.downloadFile', {name: entry.name})}
                  tooltip={t('common.download')}
                  variant="ghost"
                  size="sm"
                  icon={<ArrowDownTrayIcon width={16} height={16} />}
                  onClick={() => onDownload(entry)}
                />
              )
            }
          />
        ),
      )}
    </List>
  );
}
