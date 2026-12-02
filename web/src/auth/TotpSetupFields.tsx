import {Center} from '@astryxdesign/core/Center';
import {VStack} from '@astryxdesign/core/Stack';
import {Text} from '@astryxdesign/core/Text';
import {CodeBlock} from '@astryxdesign/core/CodeBlock';
import type {TotpSetup} from '../api';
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
  return (
    <VStack gap={4} hAlign="stretch">
      <Text>Scan this QR code with an authenticator app on your phone, then enter the code it shows.</Text>
      <Center axis="horizontal">
        <img
          src={qrImageSrc(setup.qrSvg)}
          width={QR_SIZE}
          height={QR_SIZE}
          alt="QR code to add this account to your authenticator app"
        />
      </Center>
      <VStack gap={2} hAlign="stretch">
        <Text color="secondary" size="sm">
          Cannot scan it? Enter this key in the app instead.
        </Text>
        <CodeBlock code={groupSecret(setup.secret)} hasLanguageLabel={false} width="100%" isWrapped />
      </VStack>
      <CodeField label="Code from the app" value={code} onChange={onCodeChange} isDisabled={isDisabled} />
    </VStack>
  );
}
