import {useState} from 'react';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Text} from '@astryxdesign/core/Text';
import {useToast} from '@astryxdesign/core/Toast';
import {api} from '../api';
import ConfirmDeleteDialog from '../shell/ConfirmDeleteDialog';

type Props = {
  userId: string;
  username: string;
  isEnabled: boolean;
  /** Called once the user's two-step sign-in was reset. */
  onReset: () => void;
};

/** Whether a user signs in with a code too, and resets it when they lost their phone. */
export default function TwoStepSection({userId, username, isEnabled, onReset}: Props) {
  const [isConfirming, setIsConfirming] = useState(false);
  const showToast = useToast();

  return (
    <VStack gap={2}>
      <Text weight="medium">Two-step sign-in</Text>
      <HStack gap={3} vAlign="center" hAlign="between" wrap="wrap">
        <Text color="secondary">
          {isEnabled
            ? 'On: they enter a code from an authenticator app after their password.'
            : 'Off: they sign in with their password only.'}
        </Text>
        {isEnabled && (
          <Button label="Reset two-step sign-in" size="sm" onClick={() => setIsConfirming(true)} />
        )}
      </HStack>

      <ConfirmDeleteDialog
        target={isConfirming ? userId : null}
        title={() => `Reset two-step sign-in for ${username}?`}
        description="Their authenticator app and recovery codes stop working. If two-step sign-in is required for them, they set it up again at their next sign-in; otherwise they sign in with their password only."
        actionLabel="Reset"
        onDelete={id => api.resetUserTotp(id)}
        onClose={wasReset => {
          setIsConfirming(false);
          if (wasReset) {
            showToast({body: `Reset two-step sign-in for ${username}.`});
            onReset();
          }
        }}
      />
    </VStack>
  );
}
