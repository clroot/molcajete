import {TextInput} from '@astryxdesign/core/TextInput';
import {isPasskeyNameTooLong, MAX_PASSKEY_NAME} from './mfa';

type Props = {
  value: string;
  onChange: (name: string) => void;
  isDisabled?: boolean;
  hasAutoFocus?: boolean;
  size?: 'md' | 'lg';
};

/** The name of a new passkey, to tell it from others later. */
export default function PasskeyNameField({value, onChange, isDisabled, hasAutoFocus, size}: Props) {
  return (
    <TextInput
      label="Name"
      description="To recognize it later, for example the device or key it is on."
      value={value}
      onChange={onChange}
      autoComplete="off"
      status={
        isPasskeyNameTooLong(value)
          ? {type: 'error', message: `Use at most ${MAX_PASSKEY_NAME} characters.`}
          : undefined
      }
      isDisabled={isDisabled}
      hasAutoFocus={hasAutoFocus}
      size={size}
    />
  );
}
