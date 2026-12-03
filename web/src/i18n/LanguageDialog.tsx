import {Dialog, DialogHeader} from '@astryxdesign/core/Dialog';
import {Layout, LayoutContent, LayoutFooter} from '@astryxdesign/core/Layout';
import {HStack} from '@astryxdesign/core/Stack';
import {Selector} from '@astryxdesign/core/Selector';
import {Button} from '@astryxdesign/core/Button';
import {isLocale, SUPPORTED_LOCALES, useI18n} from './index';

type Props = {
  isOpen: boolean;
  onOpenChange: (isOpen: boolean) => void;
};

/** Modal dialog for choosing the web UI language from the sidebar. */
export default function LanguageDialog({isOpen, onOpenChange}: Props) {
  const {locale, setLocale, t} = useI18n();
  return (
    <Dialog isOpen={isOpen} onOpenChange={onOpenChange} purpose="form" width={360}>
      <Layout
        height="auto"
        header={<DialogHeader title={t('language.dialogTitle')} onOpenChange={onOpenChange} />}
        content={
          <LayoutContent>
            <Selector
              label={t('language.label')}
              description={t('language.browserHint')}
              value={locale}
              onChange={value => {
                if (isLocale(value)) setLocale(value);
              }}
              options={SUPPORTED_LOCALES.map(item => ({value: item.code, label: item.nativeName}))}
            />
          </LayoutContent>
        }
        footer={
          <LayoutFooter>
            <HStack hAlign="end">
              <Button label={t('common.done')} variant="primary" onClick={() => onOpenChange(false)} />
            </HStack>
          </LayoutFooter>
        }
      />
    </Dialog>
  );
}
