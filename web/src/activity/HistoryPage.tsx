import {useCallback, useMemo, useState} from 'react';
import {Table, pixel, type TableColumn} from '@astryxdesign/core/Table';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Text} from '@astryxdesign/core/Text';
import {TextInput} from '@astryxdesign/core/TextInput';
import {DateRangeInput, type DateRange} from '@astryxdesign/core/DateRangeInput';
import {Pagination} from '@astryxdesign/core/Pagination';
import {StatusDot} from '@astryxdesign/core/StatusDot';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import {EmptyState} from '@astryxdesign/core/EmptyState';
import {ArrowDownTrayIcon, ClockIcon} from '@heroicons/react/24/outline';
import {useApiData} from '../useApiData';
import {useSettled} from '../useSettled';
import {useT} from '../i18n';
import PageFrame from '../shell/PageFrame';
import AsyncContent from '../shell/AsyncContent';
import {protocolLabel} from '../connections/protocols';
import {formatClock, formatSize} from '../recordings/format';
import RecordingLinks from '../recordings/RecordingLinks';
import {localDayStart} from '../audit/format';
import {historyCsvUrl, sessionsApi, type HistoryEntry, type HistoryFilter} from './api';
import {outcome} from './format';

const PAGE_SIZE = 50;

/** Closed sessions, most recent first, for administrators. */
export default function HistoryPage() {
  const t = useT();
  const [user, setUser] = useState('');
  const [connection, setConnection] = useState('');
  const [dates, setDates] = useState<DateRange | null>(null);

  const settledUser = useSettled(user.trim());
  const settledConnection = useSettled(connection.trim());
  const filter: HistoryFilter = useMemo(
    () => ({
      user: settledUser,
      connection: settledConnection,
      from: dates ? localDayStart(dates.start) : undefined,
      to: dates ? localDayStart(dates.end, 1) : undefined,
    }),
    [settledUser, settledConnection, dates],
  );
  // A new filter starts again from the most recent sessions.
  const [paging, setPaging] = useState({filter, page: 1});
  const page = paging.filter === filter ? paging.page : 1;
  const setPage = (next: number) => setPaging({filter, page: next});

  const fetchPage = useCallback(
    () => sessionsApi.history(filter, PAGE_SIZE, (page - 1) * PAGE_SIZE),
    [filter, page],
  );
  const entries = useApiData(fetchPage);

  const columns: TableColumn<HistoryEntry>[] = [
    {
      key: 'startedAt',
      header: t('activity.active.colStarted'),
      width: pixel(190),
      renderCell: e => <Timestamp value={e.startedAt} format="date_time" color="primary" type="body" />,
    },
    {
      key: 'username',
      header: t('activity.active.colUser'),
      renderCell: e => (
        <VStack gap={0.5}>
          <Text weight="medium">{e.username}</Text>
          {e.peerAddress && <Text color="secondary">{e.peerAddress}</Text>}
        </VStack>
      ),
    },
    {
      key: 'connectionName',
      header: t('activity.active.colConnection'),
      renderCell: e => (
        <VStack gap={0.5}>
          <Text>{e.connectionName}</Text>
          <Text color="secondary">{protocolLabel(e.protocol)}</Text>
        </VStack>
      ),
    },
    {
      key: 'endedAt',
      header: t('activity.history.colDuration'),
      align: 'end',
      width: pixel(100),
      renderCell: e => <Text>{formatClock(e.endedAt - e.startedAt)}</Text>,
    },
    {
      key: 'endStatus',
      header: t('activity.history.colEnded'),
      renderCell: e => {
        const {label, variant} = outcome(e, t);
        return (
          <VStack gap={0.5}>
            <HStack gap={2} vAlign="center">
              <StatusDot variant={variant} label={label} />
              <Text>{label}</Text>
            </HStack>
            {e.endedBy && <Text color="secondary">{t('activity.history.endedBy', {name: e.endedBy})}</Text>}
          </VStack>
        );
      },
    },
    {
      key: 'bytesToBrowser',
      header: t('activity.active.colTraffic'),
      width: pixel(150),
      renderCell: e => (
        <VStack gap={0.5}>
          <Text>{t('activity.active.received', {size: formatSize(e.bytesToBrowser)})}</Text>
          <Text color="secondary">{t('activity.active.sent', {size: formatSize(e.bytesToGuacd)})}</Text>
        </VStack>
      ),
    },
    {
      key: 'recordingIds',
      header: t('activity.active.colRecording'),
      width: pixel(110),
      renderCell: e => <RecordingLinks ids={e.recordingIds} />,
    },
  ];

  return (
    <PageFrame
      title={t('activity.history.title')}
      description={t('activity.history.description')}
      action={
        <Button
          label={t('activity.history.exportCsv')}
          icon={<ArrowDownTrayIcon width={16} height={16} />}
          onClick={() => location.assign(historyCsvUrl(filter))}
        />
      }>
      <VStack gap={4}>
        <HStack gap={3} wrap="wrap" vAlign="end">
          <TextInput
            label={t('activity.history.filterUserLabel')}
            placeholder={t('common.username')}
            value={user}
            onChange={setUser}
            hasClear
            width={200}
          />
          <TextInput
            label={t('activity.history.filterConnectionLabel')}
            placeholder={t('activity.history.filterConnectionPlaceholder')}
            value={connection}
            onChange={setConnection}
            hasClear
            width={200}
          />
          <DateRangeInput
            label={t('activity.history.filterStartedLabel')}
            value={dates}
            onChange={setDates}
            placeholder={t('activity.history.anyTime')}
          />
        </HStack>

        <AsyncContent data={entries} errorTitle={t('activity.history.loadError')}>
          {result => (
            <VStack gap={3}>
              <Table
                data={result.entries}
                columns={columns}
                idKey="id"
                hasHover
                verticalAlign="top"
                emptyState={
                  <EmptyState
                    icon={<ClockIcon width={32} height={32} />}
                    title={t('activity.history.emptyTitle')}
                    description={t('activity.history.emptyDescription')}
                  />
                }
              />
              {(page > 1 || result.hasMore) && (
                <HStack hAlign="end">
                  <Pagination
                    page={page}
                    onChange={setPage}
                    hasMore={result.hasMore}
                    pageSize={PAGE_SIZE}
                    variant="compact"
                    label={t('activity.history.paginationLabel')}
                  />
                </HStack>
              )}
            </VStack>
          )}
        </AsyncContent>
      </VStack>
    </PageFrame>
  );
}
