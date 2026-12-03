import {VStack} from '@astryxdesign/core/Stack';
import {Banner} from '@astryxdesign/core/Banner';
import {Button} from '@astryxdesign/core/Button';
import {CodeBlock} from '@astryxdesign/core/CodeBlock';
import {ArrowDownTrayIcon} from '@heroicons/react/24/outline';
import {useT} from '../i18n';
import {downloadText, recoveryCodesText} from './mfa';

type Props = {
  codes: string[];
  /** The username, for the file. */
  account: string;
};

/** New recovery codes, the one time they can be seen. */
export default function RecoveryCodesView({codes, account}: Props) {
  const t = useT();
  const download = () =>
    downloadText(`molcajete-recovery-codes-${account}.txt`, recoveryCodesText(codes, account, t));
  return (
    <VStack gap={4} hAlign="stretch">
      <Banner
        status="warning"
        title={t('auth.recovery.bannerTitle')}
        description={t('auth.recovery.bannerDescription')}
      />
      <CodeBlock
        code={codes.join('\n')}
        title={t('auth.recovery.blockTitle')}
        hasLanguageLabel={false}
        width="100%"
        endContent={
          <Button
            label={t('common.download')}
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
