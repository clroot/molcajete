import {useState} from 'react';
import {VStack} from '@astryxdesign/core/Stack';
import {TextInput} from '@astryxdesign/core/TextInput';
import {Button} from '@astryxdesign/core/Button';
import {useT} from '../i18n';

type Props = {
  value: string;
  onChange: (code: string) => void;
  /** Offers to enter a recovery code instead of a code from the app. */
  hasRecoveryCode?: boolean;
  /** Takes a recovery code only: the account has no authenticator app. */
  isRecoveryOnly?: boolean;
  /** The label of the app code; `Code` by default. */
  label?: string;
  hasAutoFocus?: boolean;
  isDisabled?: boolean;
};

/** A code from the authenticator app, or (when offered) a recovery code, or a recovery code only. */
export default function CodeField({
  value,
  onChange,
  hasRecoveryCode = false,
  isRecoveryOnly = false,
  label,
  hasAutoFocus = false,
  isDisabled = false,
}: Props) {
  const t = useT();
  const [isRecovery, setIsRecovery] = useState(isRecoveryOnly);

  const toggle = () => {
    setIsRecovery(r => !r);
    onChange('');
  };

  return (
    <VStack gap={2} hAlign="stretch">
      {isRecovery ? (
        <TextInput
          key="recovery"
          label={t('auth.codeField.recoveryLabel')}
          description={t('auth.codeField.recoveryDescription')}
          placeholder="xxxxx-xxxxx"
          value={value}
          onChange={onChange}
          autoComplete="off"
          autoCapitalize="none"
          hasAutoCorrect={false}
          hasSpellCheck={false}
          hasAutoFocus={hasAutoFocus || !isRecoveryOnly}
          isDisabled={isDisabled}
          size="lg"
        />
      ) : (
        <TextInput
          key="app"
          label={label ?? t('auth.codeField.defaultLabel')}
          description={t('auth.codeField.appDescription')}
          placeholder="123456"
          value={value}
          onChange={onChange}
          inputMode="numeric"
          autoComplete="one-time-code"
          hasAutoFocus={hasAutoFocus}
          isDisabled={isDisabled}
          size="lg"
        />
      )}
      {hasRecoveryCode && !isRecoveryOnly && (
        <Button
          label={isRecovery ? t('auth.codeField.useApp') : t('auth.codeField.useRecovery')}
          variant="ghost"
          size="sm"
          onClick={toggle}
          isDisabled={isDisabled}
        />
      )}
    </VStack>
  );
}
