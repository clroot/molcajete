import {useCallback, useState} from 'react';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {List, ListItem} from '@astryxdesign/core/List';
import {Text} from '@astryxdesign/core/Text';
import {useToast} from '@astryxdesign/core/Toast';
import {api, type Passkey} from '../api';
import {useApiData} from '../useApiData';
import AsyncContent from '../shell/AsyncContent';
import ConfirmDeleteDialog from '../shell/ConfirmDeleteDialog';
import PasskeyDescription from '../auth/PasskeyDescription';
import {hasTwoStep} from '../auth/mfa';

type Props = {
  userId: string;
  username: string;
  /** The user's authenticator app is on. */
  totpEnabled: boolean;
  /** Called once the user's two-step sign-in changed. */
  onChange: () => void;
};

/**
 * How a user signs in after their password: their passkeys and their
 * authenticator app. Removes a lost passkey, or resets everything when
 * they lost their phone.
 */
export default function TwoStepSection({userId, username, totpEnabled, onChange}: Props) {
  const passkeys = useApiData(useCallback(() => api.userPasskeys(userId), [userId]));
  const [isTotpEnabled, setIsTotpEnabled] = useState(totpEnabled);
  const [isConfirming, setIsConfirming] = useState(false);
  const [removing, setRemoving] = useState<Passkey | null>(null);
  const showToast = useToast();

  const count = passkeys.status === 'ready' ? passkeys.data.length : 0;
  const isEnabled = hasTwoStep({totpEnabled: isTotpEnabled, passkeyCount: count});
  const isLast = !isTotpEnabled && count === 1;

  return (
    <VStack gap={2}>
      <Text weight="medium">Two-step sign-in</Text>
      <AsyncContent data={passkeys} errorTitle="Could not load the user's passkeys">
        {list => (
          <VStack gap={3}>
            <HStack gap={3} vAlign="center" hAlign="between" wrap="wrap">
              <Text color="secondary">{statusText(isTotpEnabled, list.length)}</Text>
              {isEnabled && (
                <Button label="Reset two-step sign-in" size="sm" onClick={() => setIsConfirming(true)} />
              )}
            </HStack>
            {list.length > 0 && (
              <List density="compact" edge="flush" hasDividers>
                {list.map(passkey => (
                  <ListItem
                    key={passkey.id}
                    itemKey={passkey.id}
                    label={passkey.name}
                    description={<PasskeyDescription passkey={passkey} />}
                    endContent={<Button label="Remove" size="sm" onClick={() => setRemoving(passkey)} />}
                  />
                ))}
              </List>
            )}
          </VStack>
        )}
      </AsyncContent>

      <ConfirmDeleteDialog
        target={isConfirming ? userId : null}
        title={() => `Reset two-step sign-in for ${username}?`}
        description="Their passkeys, security keys, authenticator app and recovery codes stop working. If two-step sign-in is required for them, they set it up again at their next sign-in; otherwise they sign in with their password only."
        actionLabel="Reset"
        onDelete={id => api.resetUserTotp(id)}
        onClose={wasReset => {
          setIsConfirming(false);
          if (wasReset) {
            showToast({body: `Reset two-step sign-in for ${username}.`});
            setIsTotpEnabled(false);
            passkeys.reload();
            onChange();
          }
        }}
      />

      <ConfirmDeleteDialog
        target={removing}
        title={p => `Remove ${p.name}?`}
        description={
          isLast
            ? `${username} can no longer sign in with it. It is their last passkey, so two-step sign-in turns off for them.`
            : `${username} can no longer sign in with it.`
        }
        actionLabel="Remove"
        onDelete={p => api.removeUserPasskey(userId, p.id)}
        onClose={wasRemoved => {
          if (wasRemoved && removing) {
            showToast({body: `Removed ${removing.name} from ${username}.`});
            passkeys.reload();
            onChange();
          }
          setRemoving(null);
        }}
      />
    </VStack>
  );
}

function statusText(totpEnabled: boolean, passkeyCount: number): string {
  if (totpEnabled && passkeyCount > 0)
    return 'On: they use a passkey or a code from an authenticator app after their password.';
  if (passkeyCount > 0) return 'On: they use a passkey after their password.';
  if (totpEnabled) return 'On: they enter a code from an authenticator app after their password.';
  return 'Off: they sign in with their password only.';
}
