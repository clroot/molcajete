import {TextInput} from '@astryxdesign/core/TextInput';
import {useT} from '../i18n';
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
  const t = useT();
  return (
    <TextInput
      label={t('common.name')}
      description={t('auth.passkey.nameDescription')}
      value={value}
      onChange={onChange}
      autoComplete="off"
      status={
        isPasskeyNameTooLong(value)
          ? {type: 'error', message: t('auth.passkey.nameTooLong', {max: MAX_PASSKEY_NAME})}
          : undefined
      }
      isDisabled={isDisabled}
      hasAutoFocus={hasAutoFocus}
      size={size}
    />
  );
}
