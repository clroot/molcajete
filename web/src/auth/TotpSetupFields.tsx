import {Center} from '@astryxdesign/core/Center';
import {VStack} from '@astryxdesign/core/Stack';
import {Text} from '@astryxdesign/core/Text';
import {CodeBlock} from '@astryxdesign/core/CodeBlock';
import type {TotpSetup} from '../api';
import {useT} from '../i18n';
import {groupSecret, qrImageSrc} from './mfa';
import CodeField from './CodeField';

const QR_SIZE = 200;

type Props = {
  setup: TotpSetup;
  code: string;
  onCodeChange: (code: string) => void;
  isDisabled?: boolean;
};

/** Adds the account to an authenticator app, then asks for its first code. */
export default function TotpSetupFields({setup, code, onCodeChange, isDisabled}: Props) {
  const t = useT();
  return (
    <VStack gap={4} hAlign="stretch">
      <Text>{t('auth.totp.scanPrompt')}</Text>
      <Center axis="horizontal">
        <img src={qrImageSrc(setup.qrSvg)} width={QR_SIZE} height={QR_SIZE} alt={t('auth.totp.qrAlt')} />
      </Center>
      <VStack gap={2} hAlign="stretch">
        <Text color="secondary" size="sm">
          {t('auth.totp.manualKeyPrompt')}
        </Text>
        <CodeBlock code={groupSecret(setup.secret)} hasLanguageLabel={false} width="100%" isWrapped />
      </VStack>
      <CodeField
        label={t('auth.totp.codeFromApp')}
        value={code}
        onChange={onCodeChange}
        isDisabled={isDisabled}
      />
    </VStack>
  );
}
