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
            title="Sign-in lockouts"
            subtitle="Usernames and addresses that are blocked for a while after too many failed sign-ins."
            onOpenChange={() => onClose()}
          />
        }
        content={
          <LayoutContent>
            <AsyncContent data={lockouts} errorTitle="Could not load the sign-in lockouts">
              {({shared, lockouts: list, readAt}) => (
                <VStack gap={3}>
                  {!shared && (
                    <Text color="secondary">
                      Only lockouts on this server are shown. If this gateway runs on more than one server,
                      the others keep their own.
                    </Text>
                  )}
                  {list.length === 0 ? (
                    <EmptyState
                      icon={<NoLockoutsIcon />}
                      title="No one is locked out."
                      description="Everyone can sign in."
                      isCompact
                    />
                  ) : (
                    <List density="compact" edge="flush" hasDividers>
                      {list.map(lockout => (
                        <ListItem
                          key={`${lockout.kind}:${lockout.key}`}
                          itemKey={`${lockout.kind}:${lockout.key}`}
                          label={lockout.key}
                          description={describeLockout(lockout, readAt)}
                          endContent={
                            <Button label="Unlock" size="sm" onClick={() => setUnlocking(lockout)} />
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
              {hasLockouts && <Button label="Unlock everyone" onClick={() => setIsUnlockingAll(true)} />}
              <Button label="Done" variant="primary" onClick={onClose} />
            </HStack>
          </LayoutFooter>
        }
      />

      <ConfirmDeleteDialog
        target={unlocking}
        title={l => `Unlock ${l.key}?`}
        description={
          unlocking?.kind === 'address'
            ? 'Failed sign-ins from this address are forgotten, so anyone there can try again at once.'
            : 'Their failed sign-ins are forgotten, so they can sign in again at once.'
        }
        actionLabel="Unlock"
        onDelete={async l => {
          await api.unlock(unlockTarget(l));
        }}
        onClose={wasUnlocked => {
          if (wasUnlocked && unlocking) {
            showToast({body: `Unlocked ${unlocking.key}.`});
            lockouts.reload();
          }
          setUnlocking(null);
        }}
      />

      <ConfirmDeleteDialog
        target={isUnlockingAll ? true : null}
        title={() => 'Unlock everyone?'}
        description="All failed sign-ins are forgotten, so every locked-out user and address can sign in again at once."
        actionLabel="Unlock everyone"
        onDelete={async () => {
          await api.unlock({all: true});
        }}
        onClose={wasUnlocked => {
          setIsUnlockingAll(false);
          if (wasUnlocked) {
            showToast({body: 'Unlocked everyone.'});
            lockouts.reload();
          }
        }}
      />
    </>
  );
}
