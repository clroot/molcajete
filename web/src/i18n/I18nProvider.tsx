import {useEffect, type ReactNode} from 'react';
import {InternationalizationProvider} from '@astryxdesign/core/i18n';
import astryxKoKR from '@astryxdesign/core/locales/ko-KR.generated.js';
import {getLocaleInfo, useLocale} from './index';

const ASTRYX_MESSAGES = {
  'ko-KR': astryxKoKR,
};

/** Bridges the active app locale into Astryx's internationalization context and `<html lang>`. */
export function I18nProvider({children}: {children: ReactNode}) {
  const locale = useLocale();
  const info = getLocaleInfo(locale);

  useEffect(() => {
    document.documentElement.lang = locale;
  }, [locale]);

  return (
    <InternationalizationProvider locale={info.astryxLocale} messages={ASTRYX_MESSAGES}>
      {children}
    </InternationalizationProvider>
  );
}
