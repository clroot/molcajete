import {useState} from 'react';
import {VStack} from '@astryxdesign/core/Stack';
import {TextInput} from '@astryxdesign/core/TextInput';
import {Button} from '@astryxdesign/core/Button';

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
  label = 'Code',
  hasAutoFocus = false,
  isDisabled = false,
}: Props) {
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
          label="Recovery code"
          description="One of the codes you saved when you set up two-step sign-in."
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
          label={label}
          description="The 6-digit code your authenticator app shows."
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
          label={isRecovery ? 'Use the authenticator app' : 'Use a recovery code'}
          variant="ghost"
          size="sm"
          onClick={toggle}
          isDisabled={isDisabled}
        />
      )}
    </VStack>
  );
}
