import {useState} from 'react';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Text} from '@astryxdesign/core/Text';
import {useToast} from '@astryxdesign/core/Toast';
import {api, errorMessage} from '../api';
import {useT} from '../i18n';
import {unlockedUserText} from './lockouts';

/** Lets a user locked out by failed sign-ins sign in again. */
export default function UnlockSignInSection({username}: {username: string}) {
  const t = useT();
  const [isUnlocking, setIsUnlocking] = useState(false);
  const showToast = useToast();

  const unlock = async () => {
    setIsUnlocking(true);
    try {
      await api.unlock({username});
      showToast({body: unlockedUserText(username, t)});
    } catch (err) {
      showToast({body: errorMessage(err), type: 'error'});
    } finally {
      setIsUnlocking(false);
    }
  };

  return (
    <VStack gap={2}>
      <Text weight="medium">{t('users.unlock.heading')}</Text>
      <HStack gap={3} vAlign="center" hAlign="between" wrap="wrap">
        <Text color="secondary">{t('users.unlock.description')}</Text>
        <Button label={t('users.unlock.button')} size="sm" isLoading={isUnlocking} onClick={unlock} />
      </HStack>
    </VStack>
  );
}
