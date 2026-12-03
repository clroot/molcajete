import {useState} from 'react';
import {Table, pixel, type TableColumn} from '@astryxdesign/core/Table';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Badge} from '@astryxdesign/core/Badge';
import {Link} from '@astryxdesign/core/Link';
import {Text} from '@astryxdesign/core/Text';
import {MoreMenu} from '@astryxdesign/core/MoreMenu';
import {StatusDot} from '@astryxdesign/core/StatusDot';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import {EmptyState} from '@astryxdesign/core/EmptyState';
import {useToast} from '@astryxdesign/core/Toast';
import {FilmIcon} from '@heroicons/react/24/outline';
import {api, recordingFileUrl, type Recording} from '../api';
import {useApiData} from '../useApiData';
import {href, navigate} from '../route';
import {useT} from '../i18n';
import PageFrame from '../shell/PageFrame';
import AsyncContent from '../shell/AsyncContent';
import ConfirmDeleteDialog from '../shell/ConfirmDeleteDialog';
import {protocolLabel} from '../connections/protocols';
import {formatClock, formatSize} from './format';

/**
 * Recorded sessions, newest first: every one for administrators, who also
 * delete them; for other users, those they recorded from the session menu.
 */
export default function RecordingsPage({isAdmin}: {isAdmin: boolean}) {
  const t = useT();
  const recordings = useApiData(api.recordings);
  const [deleting, setDeleting] = useState<Recording | null>(null);
  const showToast = useToast();

  const columns: TableColumn<Recording>[] = [
    {
      key: 'startedAt',
      header: t('recordings.page.colSession'),
      renderCell: r => (
        <VStack gap={0.5}>
          <Link href={href.playback(r.id)} weight="medium">
            {r.connectionName}
          </Link>
          <Timestamp value={r.startedAt} format="date_time" />
        </VStack>
      ),
    },
    {
      key: 'username',
      header: t('activity.active.colUser'),
      width: pixel(160),
      renderCell: r => <Text>{r.username}</Text>,
    },
    {
      key: 'protocol',
      header: t('connections.columns.protocol'),
      width: pixel(110),
      renderCell: r => <Badge label={protocolLabel(r.protocol)} />,
    },
    {
      key: 'endedAt',
      header: t('recordings.page.colLength'),
      width: pixel(150),
      renderCell: r =>
        r.endedAt === null ? (
          <HStack gap={2} vAlign="center">
            <StatusDot variant="accent" label={t('activity.active.recording')} />
            <Text>{t('activity.active.recording')}</Text>
          </HStack>
        ) : (
          <Text>{formatClock(r.endedAt - r.startedAt)}</Text>
        ),
    },
    {
      key: 'sizeBytes',
      header: t('recordings.page.colSize'),
      align: 'end',
      width: pixel(100),
      renderCell: r => <Text>{formatSize(r.sizeBytes)}</Text>,
    },
    {
      key: 'includeKeys',
      header: t('recordings.page.colContents'),
      width: pixel(130),
      renderCell: r =>
        r.includeKeys ? (
          <HStack gap={2} vAlign="center">
            <StatusDot variant="warning" label={t('recordings.page.includesKeysLabel')} />
            <Text>{t('recordings.page.keyPresses')}</Text>
          </HStack>
        ) : null,
    },
    {
      key: 'actions',
      header: t('common.actions'),
      align: 'end',
      width: pixel(80),
      renderCell: r => (
        <HStack hAlign="end">
          <MoreMenu
            size="sm"
            label={t('recordings.page.menuLabel', {name: r.connectionName})}
            items={[
              {label: t('recordings.page.play'), onClick: () => navigate(href.playback(r.id))},
              {
                label: t('common.download'),
                onClick: () => location.assign(recordingFileUrl(r.id, true)),
              },
              // A session still being recorded cannot be deleted.
              ...(r.endedAt === null || !isAdmin
                ? []
                : [{label: t('common.delete'), onClick: () => setDeleting(r)}]),
            ]}
          />
        </HStack>
      ),
    },
  ];

  return (
    <PageFrame
      title={t('recordings.page.title')}
      description={isAdmin ? t('recordings.page.adminDescription') : t('recordings.page.userDescription')}>
      <AsyncContent data={recordings} errorTitle={t('recordings.page.loadError')}>
        {list => (
          <Table
            data={list}
            columns={columns}
            idKey="id"
            hasHover
            emptyState={
              <EmptyState
                icon={<FilmIcon width={32} height={32} />}
                title={t('recordings.page.emptyTitle')}
                description={
                  isAdmin
                    ? t('recordings.page.adminEmptyDescription')
                    : t('recordings.page.userEmptyDescription')
                }
              />
            }
          />
        )}
      </AsyncContent>

      <ConfirmDeleteDialog
        target={deleting}
        title={r => t('recordings.page.deleteTitle', {name: r.connectionName})}
        description={t('recordings.page.deleteDescription')}
        onDelete={r => api.deleteRecording(r.id)}
        onClose={deleted => {
          if (deleted) {
            showToast({body: t('recordings.page.deletedToast')});
            recordings.reload();
          }
          setDeleting(null);
        }}
      />
    </PageFrame>
  );
}
