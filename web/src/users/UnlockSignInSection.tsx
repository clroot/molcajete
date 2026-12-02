import {useState} from 'react';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Text} from '@astryxdesign/core/Text';
import {useToast} from '@astryxdesign/core/Toast';
import {api, errorMessage} from '../api';
import {unlockedUserText} from './lockouts';

/** Lets a user locked out by failed sign-ins sign in again. */
export default function UnlockSignInSection({username}: {username: string}) {
  const [isUnlocking, setIsUnlocking] = useState(false);
  const showToast = useToast();

  const unlock = async () => {
    setIsUnlocking(true);
    try {
      await api.unlock({username});
      showToast({body: unlockedUserText(username)});
    } catch (err) {
      showToast({body: errorMessage(err), type: 'error'});
    } finally {
      setIsUnlocking(false);
    }
  };

  return (
    <VStack gap={2}>
      <Text weight="medium">Failed sign-ins</Text>
      <HStack gap={3} vAlign="center" hAlign="between" wrap="wrap">
        <Text color="secondary">
          If this user was locked out by failed sign-ins, they can sign in again at once.
        </Text>
        <Button label="Unlock sign-in" size="sm" isLoading={isUnlocking} onClick={unlock} />
      </HStack>
    </VStack>
  );
}
