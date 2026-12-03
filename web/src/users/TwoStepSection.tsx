import {useCallback, useState} from 'react';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {List, ListItem} from '@astryxdesign/core/List';
import {Text} from '@astryxdesign/core/Text';
import {useToast} from '@astryxdesign/core/Toast';
import {api, type Passkey} from '../api';
import {useApiData} from '../useApiData';
import {useT, type TranslateFn} from '../i18n';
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
  const t = useT();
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
      <Text weight="medium">{t('users.twoStep.heading')}</Text>
      <AsyncContent data={passkeys} errorTitle={t('users.twoStep.loadError')}>
        {list => (
          <VStack gap={3}>
            <HStack gap={3} vAlign="center" hAlign="between" wrap="wrap">
              <Text color="secondary">{statusText(isTotpEnabled, list.length, t)}</Text>
              {isEnabled && (
                <Button
                  label={t('users.twoStep.resetButton')}
                  size="sm"
                  onClick={() => setIsConfirming(true)}
                />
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
                    endContent={
                      <Button label={t('common.remove')} size="sm" onClick={() => setRemoving(passkey)} />
                    }
                  />
                ))}
              </List>
            )}
          </VStack>
        )}
      </AsyncContent>

      <ConfirmDeleteDialog
        target={isConfirming ? userId : null}
        title={() => t('users.twoStep.resetTitle', {username})}
        description={t('users.twoStep.resetDescription')}
        actionLabel={t('users.twoStep.resetAction')}
        onDelete={id => api.resetUserTotp(id)}
        onClose={wasReset => {
          setIsConfirming(false);
          if (wasReset) {
            showToast({body: t('users.twoStep.resetToast', {username})});
            setIsTotpEnabled(false);
            passkeys.reload();
            onChange();
          }
        }}
      />

      <ConfirmDeleteDialog
        target={removing}
        title={p => t('users.twoStep.removeTitle', {name: p.name})}
        description={
          isLast
            ? t('users.twoStep.removeLastDescription', {username})
            : t('users.twoStep.removeDescription', {username})
        }
        actionLabel={t('common.remove')}
        onDelete={p => api.removeUserPasskey(userId, p.id)}
        onClose={wasRemoved => {
          if (wasRemoved && removing) {
            showToast({body: t('users.twoStep.removedToast', {name: removing.name, username})});
            passkeys.reload();
            onChange();
          }
          setRemoving(null);
        }}
      />
    </VStack>
  );
}

function statusText(totpEnabled: boolean, passkeyCount: number, t: TranslateFn): string {
  if (totpEnabled && passkeyCount > 0) return t('users.twoStep.statusBoth');
  if (passkeyCount > 0) return t('users.twoStep.statusPasskeys');
  if (totpEnabled) return t('users.twoStep.statusApp');
  return t('users.twoStep.statusOff');
}
