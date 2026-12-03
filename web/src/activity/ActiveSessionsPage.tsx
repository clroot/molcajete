import {useEffect, useState} from 'react';
import {Table, pixel, type TableColumn} from '@astryxdesign/core/Table';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {AlertDialog} from '@astryxdesign/core/AlertDialog';
import {Button} from '@astryxdesign/core/Button';
import {Text} from '@astryxdesign/core/Text';
import {StatusDot} from '@astryxdesign/core/StatusDot';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import {EmptyState} from '@astryxdesign/core/EmptyState';
import {useToast} from '@astryxdesign/core/Toast';
import {SignalIcon} from '@heroicons/react/24/outline';
import {errorMessage, type User} from '../api';
import {useApiData} from '../useApiData';
import {href} from '../route';
import {useT} from '../i18n';
import PageFrame from '../shell/PageFrame';
import AsyncContent from '../shell/AsyncContent';
import {protocolLabel} from '../connections/protocols';
import {formatClock, formatSize} from '../recordings/format';
import RecordingLinks from '../recordings/RecordingLinks';
import {sessionsApi, type LiveSession} from './api';

/** How often the list refreshes while the page is visible. */
const REFRESH_MS = 3000;

/** Calls `reload` every few seconds while the page is visible. */
function useRefresh(reload: () => void) {
  useEffect(() => {
    const timer = setInterval(() => {
      if (document.visibilityState === 'visible') reload();
    }, REFRESH_MS);
    return () => clearInterval(timer);
  }, [reload]);
}

/** Who is connected to what right now, for administrators. */
export default function ActiveSessionsPage({currentUser}: {currentUser: User}) {
  const t = useT();
  const sessions = useApiData(sessionsApi.live);
  const {reload} = sessions;
  useRefresh(reload);
  const [ending, setEnding] = useState<LiveSession | 'all' | null>(null);
  const [isEnding, setIsEnding] = useState(false);
  const showToast = useToast();

  const others =
    sessions.status === 'ready' ? sessions.data.filter(s => s.userId !== currentUser.id).length : 0;

  const confirm = async () => {
    if (ending === null) return;
    setIsEnding(true);
    try {
      if (ending === 'all') {
        const {ended} = await sessionsApi.endAll();
        showToast({
          body:
            ended === 1
              ? t('activity.active.endedOneToast')
              : t('activity.active.endedManyToast', {count: ended}),
        });
      } else {
        await sessionsApi.end(ending.id);
        showToast({body: t('activity.active.endedUserToast', {username: ending.username})});
      }
      setEnding(null);
    } catch (err) {
      showToast({body: errorMessage(err), type: 'error'});
    } finally {
      setIsEnding(false);
      reload();
    }
  };

  const owners = new Map(sessions.status === 'ready' ? sessions.data.map(s => [s.id, s.username]) : []);
  const joinedAs = (s: LiveSession) => {
    const owner = (s.joinedTo && owners.get(s.joinedTo)) ?? t('activity.active.anotherUser');
    if (s.joinKind === 'shadow') return t('activity.active.watchingShadow', {owner});
    return s.readOnly
      ? t('activity.active.watchingLink', {owner})
      : t('activity.active.controllingLink', {owner});
  };

  const columns: TableColumn<LiveSession>[] = [
    {
      key: 'username',
      header: t('activity.active.colUser'),
      renderCell: s => (
        <VStack gap={0.5}>
          <Text weight="medium">
            {s.userId === currentUser.id ? `${s.username}${t('common.youSuffix')}` : s.username}
          </Text>
          {s.joinKind && <Text color="secondary">{joinedAs(s)}</Text>}
          {s.peer && <Text color="secondary">{s.peer}</Text>}
        </VStack>
      ),
    },
    {
      key: 'connectionName',
      header: t('activity.active.colConnection'),
      renderCell: s => (
        <VStack gap={0.5}>
          <Text>{s.connectionName}</Text>
          <Text color="secondary">{protocolLabel(s.protocol)}</Text>
        </VStack>
      ),
    },
    {
      key: 'startedAt',
      header: t('activity.active.colStarted'),
      width: pixel(190),
      renderCell: s => (
        <VStack gap={0.5}>
          <Timestamp value={s.startedAt} format="date_time" color="primary" type="body" />
          <Text color="secondary">{formatClock(Date.now() - s.startedAt)}</Text>
        </VStack>
      ),
    },
    {
      key: 'bytesToBrowser',
      header: t('activity.active.colTraffic'),
      width: pixel(150),
      renderCell: s => (
        <VStack gap={0.5}>
          <Text>{t('activity.active.received', {size: formatSize(s.bytesToBrowser)})}</Text>
          <Text color="secondary">{t('activity.active.sent', {size: formatSize(s.bytesToGuacd)})}</Text>
        </VStack>
      ),
    },
    {
      key: 'rttMs',
      header: t('activity.active.colRoundTrip'),
      align: 'end',
      width: pixel(110),
      renderCell: s => (
        <Text color={s.rttMs === null ? 'secondary' : 'primary'}>
          {s.rttMs === null ? t('common.dash') : t('activity.active.rttMs', {ms: s.rttMs})}
        </Text>
      ),
    },
    {
      key: 'recordingIds',
      header: t('activity.active.colRecording'),
      width: pixel(130),
      renderCell: s =>
        s.recording ? (
          <VStack gap={0.5}>
            <HStack gap={2} vAlign="center">
              <StatusDot variant="error" label={t('activity.active.recording')} isPulsing />
              <Text>{t('activity.active.recording')}</Text>
            </HStack>
            <RecordingLinks ids={s.recordingIds} />
          </VStack>
        ) : (
          <RecordingLinks ids={s.recordingIds} />
        ),
    },
    {
      key: 'actions',
      header: t('common.actions'),
      align: 'end',
      width: pixel(160),
      renderCell: s => (
        <HStack hAlign="end" gap={2} vAlign="center">
          {s.joinKind === null && s.userId !== currentUser.id && (
            <Button
              label={t('activity.active.watch')}
              size="sm"
              variant="secondary"
              href={href.watch(s.id)}
              tooltip={t('activity.active.watchTooltip')}
            />
          )}
          <Button
            label={t('activity.active.end')}
            size="sm"
            variant="destructive"
            onClick={() => setEnding(s)}
          />
        </HStack>
      ),
    },
  ];

  return (
    <PageFrame
      title={t('activity.active.title')}
      description={t('activity.active.description')}
      action={
        <Button
          label={t('activity.active.endAll')}
          variant="destructive"
          isDisabled={others === 0}
          tooltip={others === 0 ? t('activity.active.noOtherSessionsTooltip') : undefined}
          onClick={() => setEnding('all')}
        />
      }>
      <AsyncContent data={sessions} errorTitle={t('activity.active.loadError')}>
        {list => (
          <Table
            data={list}
            columns={columns}
            idKey="id"
            hasHover
            verticalAlign="top"
            emptyState={
              <EmptyState
                icon={<SignalIcon width={32} height={32} />}
                title={t('activity.active.emptyTitle')}
                description={t('activity.active.emptyDescription')}
              />
            }
          />
        )}
      </AsyncContent>

      <AlertDialog
        isOpen={ending !== null}
        onOpenChange={open => !open && setEnding(null)}
        title={
          ending === 'all'
            ? t('activity.active.endAllTitle')
            : ending
              ? t('activity.active.endOneTitle', {
                  username: ending.username,
                  connection: ending.connectionName,
                })
              : ''
        }
        description={
          ending === 'all' ? t('activity.active.endAllDescription') : t('activity.active.endOneDescription')
        }
        actionLabel={ending === 'all' ? t('activity.active.endAll') : t('activity.active.endSessionAction')}
        isActionLoading={isEnding}
        onAction={confirm}
      />
    </PageFrame>
  );
}
