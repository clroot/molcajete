import {useState} from 'react';
import {Dialog, DialogHeader} from '@astryxdesign/core/Dialog';
import {Layout, LayoutContent, LayoutFooter} from '@astryxdesign/core/Layout';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {EmptyState} from '@astryxdesign/core/EmptyState';
import {List, ListItem} from '@astryxdesign/core/List';
import {Text} from '@astryxdesign/core/Text';
import {useToast} from '@astryxdesign/core/Toast';
import {LockOpenIcon} from '@heroicons/react/24/outline';
import {api, type Lockout} from '../api';
import {useApiData} from '../useApiData';
import {useT} from '../i18n';
import AsyncContent from '../shell/AsyncContent';
import ConfirmDeleteDialog from '../shell/ConfirmDeleteDialog';
import {describeLockout, unlockTarget} from './lockouts';

type Props = {
  isOpen: boolean;
  onClose: () => void;
};

/** Lists who is locked out after failed sign-ins, and unlocks them. */
export default function LockoutsDialog({isOpen, onClose}: Props) {
  return (
    <Dialog isOpen={isOpen} onOpenChange={open => !open && onClose()} width={520}>
      {isOpen && <LockoutsContent onClose={onClose} />}
    </Dialog>
  );
}

/** The lockouts, with the time they were read at to say how long each still lasts. */
async function loadLockouts() {
  const lockouts = await api.lockouts();
  return {...lockouts, readAt: Date.now()};
}

const NoLockoutsIcon = () => <LockOpenIcon width={32} height={32} />;

function LockoutsContent({onClose}: {onClose: () => void}) {
  const t = useT();
  const lockouts = useApiData(loadLockouts);
  const [unlocking, setUnlocking] = useState<Lockout | null>(null);
  const [isUnlockingAll, setIsUnlockingAll] = useState(false);
  const showToast = useToast();
  const hasLockouts = lockouts.status === 'ready' && lockouts.data.lockouts.length > 0;

  return (
    <>
      <Layout
        height="auto"
        header={
          <DialogHeader
            title={t('users.lockouts.title')}
            subtitle={t('users.lockouts.subtitle')}
            onOpenChange={() => onClose()}
          />
        }
        content={
          <LayoutContent>
            <AsyncContent data={lockouts} errorTitle={t('users.lockouts.loadError')}>
              {({shared, lockouts: list, readAt}) => (
                <VStack gap={3}>
                  {!shared && <Text color="secondary">{t('users.lockouts.unsharedNotice')}</Text>}
                  {list.length === 0 ? (
                    <EmptyState
                      icon={<NoLockoutsIcon />}
                      title={t('users.lockouts.emptyTitle')}
                      description={t('users.lockouts.emptyDescription')}
                      isCompact
                    />
                  ) : (
                    <List density="compact" edge="flush" hasDividers>
                      {list.map(lockout => (
                        <ListItem
                          key={`${lockout.kind}:${lockout.key}`}
                          itemKey={`${lockout.kind}:${lockout.key}`}
                          label={lockout.key}
                          description={describeLockout(lockout, readAt, t)}
                          endContent={
                            <Button
                              label={t('users.lockouts.unlock')}
                              size="sm"
                              onClick={() => setUnlocking(lockout)}
                            />
                          }
                        />
                      ))}
                    </List>
                  )}
                </VStack>
              )}
            </AsyncContent>
          </LayoutContent>
        }
        footer={
          <LayoutFooter>
            <HStack gap={2} hAlign="end">
              {hasLockouts && (
                <Button label={t('users.lockouts.unlockEveryone')} onClick={() => setIsUnlockingAll(true)} />
              )}
              <Button label={t('common.done')} variant="primary" onClick={onClose} />
            </HStack>
          </LayoutFooter>
        }
      />

      <ConfirmDeleteDialog
        target={unlocking}
        title={l => t('users.lockouts.unlockTitle', {target: l.key})}
        description={
          unlocking?.kind === 'address'
            ? t('users.lockouts.unlockAddressDescription')
            : t('users.lockouts.unlockUserDescription')
        }
        actionLabel={t('users.lockouts.unlock')}
        onDelete={async l => {
          await api.unlock(unlockTarget(l));
        }}
        onClose={wasUnlocked => {
          if (wasUnlocked && unlocking) {
            showToast({body: t('users.lockouts.unlockedToast', {target: unlocking.key})});
            lockouts.reload();
          }
          setUnlocking(null);
        }}
      />

      <ConfirmDeleteDialog
        target={isUnlockingAll ? true : null}
        title={() => t('users.lockouts.unlockAllTitle')}
        description={t('users.lockouts.unlockAllDescription')}
        actionLabel={t('users.lockouts.unlockEveryone')}
        onDelete={async () => {
          await api.unlock({all: true});
        }}
        onClose={wasUnlocked => {
          setIsUnlockingAll(false);
          if (wasUnlocked) {
            showToast({body: t('users.lockouts.unlockedAllToast')});
            lockouts.reload();
          }
        }}
      />
    </>
  );
}
