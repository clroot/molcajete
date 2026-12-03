import {useCallback, useState} from 'react';
import {Table, pixel, type TableColumn} from '@astryxdesign/core/Table';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Code} from '@astryxdesign/core/Code';
import {Text} from '@astryxdesign/core/Text';
import {MoreMenu} from '@astryxdesign/core/MoreMenu';
import {StatusDot} from '@astryxdesign/core/StatusDot';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import {EmptyState} from '@astryxdesign/core/EmptyState';
import {SegmentedControl, SegmentedControlItem} from '@astryxdesign/core/SegmentedControl';
import {useToast} from '@astryxdesign/core/Toast';
import {CommandLineIcon} from '@heroicons/react/24/outline';
import {api, type ApiToken, type CreatedApiToken, type User} from '../api';
import {useApiData} from '../useApiData';
import {useT} from '../i18n';
import PageFrame from '../shell/PageFrame';
import AsyncContent from '../shell/AsyncContent';
import ConfirmDeleteDialog from '../shell/ConfirmDeleteDialog';
import CreateTokenDialog from './CreateTokenDialog';
import TokenCreatedDialog from './TokenCreatedDialog';
import {isExpired} from './format';

type Scope = 'mine' | 'all';

/** The signed-in user's API tokens; administrators can list everyone's. */
export default function TokensPage({user}: {user: User}) {
  const t = useT();
  const [scope, setScope] = useState<Scope>('mine');
  const tokens = useApiData(useCallback(() => api.apiTokens(scope), [scope]));
  const [isCreating, setIsCreating] = useState(false);
  const [created, setCreated] = useState<CreatedApiToken | null>(null);
  const [revoking, setRevoking] = useState<ApiToken | null>(null);
  const showToast = useToast();

  const columns: TableColumn<ApiToken>[] = [
    {
      key: 'name',
      header: t('tokens.page.colToken'),
      renderCell: token => (
        <VStack gap={0.5} hAlign="start">
          <Text weight="medium">{token.name}</Text>
          <Code color="secondary">{`${token.prefix}…`}</Code>
        </VStack>
      ),
    },
    ...(scope === 'all'
      ? [
          {
            key: 'username',
            header: t('tokens.page.colOwner'),
            width: pixel(160),
            renderCell: (token: ApiToken) => <Text>{token.username}</Text>,
          },
        ]
      : []),
    {
      key: 'allowedIps',
      header: t('tokens.page.colAllowedFrom'),
      width: pixel(200),
      renderCell: token =>
        token.allowedIps.length === 0 ? (
          <Text color="secondary">{t('tokens.page.anyAddress')}</Text>
        ) : (
          <Text>{token.allowedIps.join(', ')}</Text>
        ),
    },
    {
      key: 'lastUsedAt',
      header: t('tokens.page.colLastUsed'),
      width: pixel(200),
      renderCell: token =>
        token.lastUsedAt === null ? (
          <Text color="secondary">{t('common.never')}</Text>
        ) : (
          <VStack gap={0.5}>
            <Timestamp value={token.lastUsedAt} format="auto" color="primary" type="body" />
            {token.lastUsedFrom && <Text color="secondary">{token.lastUsedFrom}</Text>}
          </VStack>
        ),
    },
    {
      key: 'expiresAt',
      header: t('tokens.page.colExpires'),
      width: pixel(180),
      renderCell: token =>
        isExpired(token) ? (
          <HStack gap={2} vAlign="center">
            <StatusDot variant="error" label={t('tokens.page.expired')} />
            <Text>{t('tokens.page.expired')}</Text>
          </HStack>
        ) : (
          <Timestamp value={token.expiresAt} format="date" color="primary" type="body" />
        ),
    },
    {
      key: 'actions',
      header: t('common.actions'),
      align: 'end',
      width: pixel(80),
      renderCell: token => (
        <HStack hAlign="end">
          <MoreMenu
            size="sm"
            label={t('common.optionsFor', {name: token.name})}
            items={[{label: t('tokens.page.revoke'), onClick: () => setRevoking(token)}]}
          />
        </HStack>
      ),
    },
  ];

  return (
    <PageFrame
      title={t('tokens.page.title')}
      description={t('tokens.page.description')}
      action={
        <HStack gap={3} vAlign="center" wrap="wrap">
          {user.isAdmin && (
            <SegmentedControl
              label={t('tokens.page.scopeLabel')}
              value={scope}
              onChange={value => setScope(value as Scope)}>
              <SegmentedControlItem value="mine" label={t('tokens.page.scopeMine')} />
              <SegmentedControlItem value="all" label={t('tokens.page.scopeAll')} />
            </SegmentedControl>
          )}
          <Button label={t('tokens.page.newToken')} variant="primary" onClick={() => setIsCreating(true)} />
        </HStack>
      }>
      <AsyncContent data={tokens} errorTitle={t('tokens.page.loadError')}>
        {list => (
          <Table
            data={list}
            columns={columns}
            idKey="id"
            hasHover
            emptyState={
              <EmptyState
                icon={<CommandLineIcon width={32} height={32} />}
                title={t('tokens.page.emptyTitle')}
                description={t('tokens.page.emptyDescription')}
              />
            }
          />
        )}
      </AsyncContent>

      {isCreating && (
        <CreateTokenDialog
          onClose={() => setIsCreating(false)}
          onCreated={token => {
            setIsCreating(false);
            setCreated(token);
            tokens.reload();
          }}
        />
      )}
      <TokenCreatedDialog created={created} onClose={() => setCreated(null)} />

      <ConfirmDeleteDialog
        target={revoking}
        title={token => t('tokens.page.revokeTitle', {name: token.name})}
        description={t('tokens.page.revokeDescription')}
        actionLabel={t('tokens.page.revoke')}
        onDelete={token => api.revokeApiToken(token.id)}
        onClose={revoked => {
          if (revoked) {
            showToast({body: t('tokens.page.revokedToast')});
            tokens.reload();
          }
          setRevoking(null);
        }}
      />
    </PageFrame>
  );
}
