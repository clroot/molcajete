// Built from the Astryx `login` page template.
import {useEffect, useState, type CSSProperties, type FormEvent} from 'react';
import {VStack} from '@astryxdesign/core/Layout';
import {Center} from '@astryxdesign/core/Center';
import {Text, Heading} from '@astryxdesign/core/Text';
import {TextInput} from '@astryxdesign/core/TextInput';
import {Button} from '@astryxdesign/core/Button';
import {Card} from '@astryxdesign/core/Card';
import {Banner} from '@astryxdesign/core/Banner';
import {Divider} from '@astryxdesign/core/Divider';
import {Spinner} from '@astryxdesign/core/Spinner';
import {
  api,
  errorMessage,
  OIDC_LOGIN_URL,
  type AuthProviders,
  type Me,
  type MfaMethods,
  type TotpSetup,
} from '../api';
import {useT, type TranslateFn} from '../i18n';
import LanguageSelector from '../i18n/LanguageSelector';
import {loginErrorMessage, takeLoginErrorCode} from './loginError';
import {isMfaStep} from './mfa';
import {askForPasskey, canUsePasskeys, hasPasskeySetup, hasPasskeyStep} from './passkey';
import {EnrollStep, PasskeyEnrollStep, RecoveryCodesStep, VerifyStep} from './LoginSteps';
import Logo from '../shell/Logo';

// Standalone auth page paints its own body background (no host shell).
const pageStyle: CSSProperties = {
  minHeight: '100%',
  backgroundColor: 'var(--color-background-body)',
};
// Cap the column at 400px but let it shrink to fit narrow screens (Stack
// has no maxWidth prop, so it's set here).
const contentStyle: CSSProperties = {
  width: '100%',
  maxWidth: 400,
};

// Without an answer from the gateway, offer what always worked.
const PASSWORD_ONLY: AuthProviders = {passwordLogin: true, oidc: null, ldap: false, passkeys: false};

// An error from single sign-on arrives in the address of a fresh page load;
// it is shown the first time the login page appears only.
let errorCodeAtStartup = takeLoginErrorCode();

/**
 * Where a password sign-in is: the password, then a passkey or a code when
 * the account uses two-step sign-in.
 */
type Step =
  | {name: 'password'}
  | {name: 'verify'; methods: MfaMethods}
  | {name: 'enrollPasskey'}
  | {name: 'enroll'; setup: TotpSetup}
  | {name: 'recoveryCodes'; user: Me; codes: string[]};

const PASSWORD: Step = {name: 'password'};

function heading(step: Step, t: TranslateFn): {title: string; subtitle: string} {
  switch (step.name) {
    case 'password':
      return {title: t('auth.login.title'), subtitle: t('auth.login.subtitle')};
    case 'verify':
      return {title: t('auth.login.twoStepTitle'), subtitle: verifySubtitle(step.methods, t)};
    case 'enrollPasskey':
      return {
        title: t('auth.login.enrollTitle'),
        subtitle: t('auth.login.enrollPasskeySubtitle'),
      };
    case 'enroll':
      return {
        title: t('auth.login.enrollTitle'),
        subtitle: t('auth.login.enrollTotpSubtitle'),
      };
    case 'recoveryCodes':
      return {title: t('auth.login.recoveryTitle'), subtitle: t('auth.login.recoverySubtitle')};
  }
}

function verifySubtitle(methods: MfaMethods, t: TranslateFn): string {
  if (hasPasskeyStep(methods)) return t('auth.login.verifyPasskey');
  if (methods.totp) return t('auth.login.verifyTotp');
  return t('auth.login.verifyRecovery');
}

export default function LoginPage({onSignedIn}: {onSignedIn: (user: Me) => void}) {
  const t = useT();
  const [providers, setProviders] = useState<AuthProviders | null>(null);
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [isLoading, setIsLoading] = useState(false);
  const [isPasskeyLoading, setIsPasskeyLoading] = useState(false);
  const [startupErrorCode, setStartupErrorCode] = useState<string | null>(errorCodeAtStartup);
  const [error, setError] = useState('');
  const [step, setStep] = useState<Step>(PASSWORD);

  useEffect(() => {
    errorCodeAtStartup = null;
    api.providers().then(setProviders, () => setProviders(PASSWORD_ONLY));
  }, []);

  const clearErrors = () => {
    setStartupErrorCode(null);
    setError('');
  };

  const handleSignIn = async (event?: FormEvent) => {
    event?.preventDefault();
    clearErrors();
    if (!username || !password) {
      setError(t('auth.login.missingCredentials'));
      return;
    }
    setIsLoading(true);
    try {
      const result = await api.login(username, password);
      if (!isMfaStep(result)) {
        onSignedIn(result);
        return;
      }
      setStep(
        result.mfa === 'verify'
          ? {name: 'verify', methods: result.methods}
          : hasPasskeySetup(result.methods)
            ? {name: 'enrollPasskey'}
            : {name: 'enroll', setup: await api.loginTotpSetup()},
      );
      setIsLoading(false);
    } catch (err) {
      setError(errorMessage(err));
      setIsLoading(false);
    }
  };

  const signInWithPasskey = async () => {
    clearErrors();
    setIsPasskeyLoading(true);
    try {
      const user = await askForPasskey(api.passkeyStart, api.passkeyFinish);
      if (user !== null) {
        onSignedIn(user);
        return;
      }
    } catch (err) {
      setError(errorMessage(err));
    }
    setIsPasskeyLoading(false);
  };

  const enrolled = (user: Me, codes: string[]) => {
    if (codes.length === 0) onSignedIn(user);
    else setStep({name: 'recoveryCodes', user, codes});
  };

  const restart = (message = '') => {
    setStep(PASSWORD);
    setPassword('');
    setStartupErrorCode(null);
    setError(message);
  };

  const {title, subtitle} = heading(step, t);
  const shownError = startupErrorCode ? loginErrorMessage(startupErrorCode, t) : error;
  const hasPasskeySignIn =
    providers !== null && providers.passwordLogin && providers.passkeys && canUsePasskeys();

  return (
    <Center role="main" axis="both" padding={6} style={pageStyle}>
      <VStack gap={4} hAlign="center" style={contentStyle}>
        <VStack gap={2} hAlign="center">
          <Logo size={48} />
          <Text type="body" weight="bold" size="lg">
            {t('app.name')}
          </Text>
        </VStack>

        <Card padding={8} width="100%">
          <VStack gap={4} hAlign="stretch">
            <VStack gap={1} hAlign="center">
              <Heading level={2} accessibilityLevel={1}>
                {title}
              </Heading>
              <Text type="body" color="secondary" size="sm" justify="center">
                {subtitle}
              </Text>
            </VStack>

            {step.name === 'verify' ? (
              <VerifyStep methods={step.methods} onSignedIn={onSignedIn} onRestart={restart} />
            ) : step.name === 'enrollPasskey' ? (
              <PasskeyEnrollStep
                onEnrolled={enrolled}
                onUseApp={async () => setStep({name: 'enroll', setup: await api.loginTotpSetup()})}
                onRestart={restart}
              />
            ) : step.name === 'enroll' ? (
              <EnrollStep setup={step.setup} onEnrolled={enrolled} onRestart={restart} />
            ) : step.name === 'recoveryCodes' ? (
              <RecoveryCodesStep
                codes={step.codes}
                username={step.user.username}
                onContinue={() => onSignedIn(step.user)}
              />
            ) : (
              <>
                {shownError && <Banner status="error" title={shownError} container="card" />}
                {providers === null ? (
                  <Center axis="both" padding={4}>
                    <Spinner size="lg" />
                  </Center>
                ) : (
                  <>
                    {providers.oidc && (
                      <Button
                        label={t('auth.login.signInWithProvider', {provider: providers.oidc.displayName})}
                        href={OIDC_LOGIN_URL}
                        variant={providers.passwordLogin ? 'secondary' : 'primary'}
                        size="lg"
                      />
                    )}
                    {providers.oidc && providers.passwordLogin && <Divider label={t('common.or')} />}
                    {providers.passwordLogin && (
                      <form onSubmit={handleSignIn} noValidate>
                        <VStack gap={4} hAlign="stretch">
                          <TextInput
                            label={t('common.username')}
                            value={username}
                            onChange={setUsername}
                            autoComplete="username"
                            autoCapitalize="none"
                            hasAutoCorrect={false}
                            hasAutoFocus
                            size="lg"
                          />

                          <TextInput
                            label={t('common.password')}
                            value={password}
                            onChange={setPassword}
                            type="password"
                            autoComplete="current-password"
                            size="lg"
                          />

                          <Button
                            label={t('auth.login.title')}
                            type="submit"
                            variant="primary"
                            size="lg"
                            isLoading={isLoading}
                            isDisabled={isPasskeyLoading}
                          />
                        </VStack>
                      </form>
                    )}
                    {hasPasskeySignIn && (
                      <>
                        <Divider label={t('common.or')} />
                        <Button
                          label={t('auth.login.signInWithPasskey')}
                          variant="secondary"
                          size="lg"
                          isLoading={isPasskeyLoading}
                          isDisabled={isLoading}
                          onClick={signInWithPasskey}
                        />
                      </>
                    )}
                  </>
                )}
              </>
            )}
          </VStack>
        </Card>

        <LanguageSelector />
      </VStack>
    </Center>
  );
}
