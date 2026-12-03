import {StrictMode} from 'react';
import {createRoot} from 'react-dom/client';
import {Theme} from '@astryxdesign/core/theme';
import {themes, defaultThemeSlug} from './astryx-themes';
import {I18nProvider} from './i18n/I18nProvider';
import App from './App';
import './globals.css';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <I18nProvider>
      <Theme theme={themes[defaultThemeSlug]}>
        <App />
      </Theme>
    </I18nProvider>
  </StrictMode>,
);
