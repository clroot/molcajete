import {Selector} from '@astryxdesign/core/Selector';
import {GlobeAltIcon} from '@heroicons/react/24/outline';
import {isLocale, SUPPORTED_LOCALES, useI18n} from './index';

/** Compact language selector for standalone pages such as sign-in. */
export default function LanguageSelector() {
  const {locale, setLocale, t} = useI18n();
  return (
    <Selector
      variant="ghost"
      size="sm"
      isLabelHidden
      label={t('language.label')}
      startIcon={GlobeAltIcon}
      value={locale}
      onChange={value => {
        if (isLocale(value)) setLocale(value);
      }}
      options={SUPPORTED_LOCALES.map(item => ({value: item.code, label: item.nativeName}))}
    />
  );
}
