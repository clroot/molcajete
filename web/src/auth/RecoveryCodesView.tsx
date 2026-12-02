import {VStack} from '@astryxdesign/core/Stack';
import {Banner} from '@astryxdesign/core/Banner';
import {Button} from '@astryxdesign/core/Button';
import {CodeBlock} from '@astryxdesign/core/CodeBlock';
import {ArrowDownTrayIcon} from '@heroicons/react/24/outline';
import {downloadText, recoveryCodesText} from './mfa';

type Props = {
  codes: string[];
  /** The username, for the file. */
  account: string;
};

/** New recovery codes, the one time they can be seen. */
export default function RecoveryCodesView({codes, account}: Props) {
  const download = () =>
    downloadText(`molcajete-recovery-codes-${account}.txt`, recoveryCodesText(codes, account));
  return (
    <VStack gap={4} hAlign="stretch">
      <Banner
        status="warning"
        title="Save your recovery codes"
        description="If you lose your phone or your passkey, each code signs you in once instead. They are not shown again."
      />
      <CodeBlock
        code={codes.join('\n')}
        title="Recovery codes"
        hasLanguageLabel={false}
        width="100%"
        endContent={
          <Button
            label="Download"
            variant="ghost"
            size="sm"
            icon={<ArrowDownTrayIcon width={16} height={16} />}
            onClick={download}
          />
        }
      />
    </VStack>
  );
}
