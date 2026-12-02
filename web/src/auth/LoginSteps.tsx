// The steps of a password sign-in after the password, for accounts with
// two-step sign-in.
import {useState, type FormEvent} from 'react';
import {VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Banner} from '@astryxdesign/core/Banner';
import {Divider} from '@astryxdesign/core/Divider';
import {api, errorMessage, type Me, type MfaMethods, type TotpSetup} from '../api';
import {DEFAULT_PASSKEY_NAME, isPasskeyNameTooLong, isSignInExpired} from './mfa';
import {askForPasskey, createPasskey, hasPasskeyStep} from './passkey';
import CodeField from './CodeField';
import PasskeyNameField from './PasskeyNameField';
import TotpSetupFields from './TotpSetupFields';
import RecoveryCodesView from './RecoveryCodesView';

type RestartProps = {
  /** Back to the password form, with why when the sign-in expired. */
  onRestart: (error?: string) => void;
};

type VerifyProps = RestartProps & {
  methods: MfaMethods;
  onSignedIn: (user: Me) => void;
};

/** Asks for a passkey, a code from the authenticator app, or a recovery code. */
export function VerifyStep({methods, onSignedIn, onRestart}: VerifyProps) {
  const hasPasskey = hasPasskeyStep(methods);
  const [isCodeShown, setIsCodeShown] = useState(!hasPasskey);
  const [code, setCode] = useState('');
  const [error, setError] = useState('');
  const [isLoading, setIsLoading] = useState(false);

  const signInWithPasskey = async () => {
    setError('');
    setIsLoading(true);
    try {
      const user = await askForPasskey(api.loginPasskeyStart, api.loginPasskeyFinish);
      if (user !== null) {
        onSignedIn(user);
        return;
      }
    } catch (err) {
      if (isSignInExpired(err)) {
        onRestart(errorMessage(err));
        return;
      }
      setError(errorMessage(err));
    }
    setIsLoading(false);
  };

  const showCode = (isShown: boolean) => {
    setError('');
    setCode('');
    setIsCodeShown(isShown);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    if (!code.trim()) {
      setError('Enter the code.');
      return;
    }
    setIsLoading(true);
    try {
      onSignedIn(await api.loginCode(code.trim()));
    } catch (err) {
      if (isSignInExpired(err)) {
        onRestart(errorMessage(err));
        return;
      }
      setError(errorMessage(err));
      setIsLoading(false);
    }
  };

  if (!isCodeShown) {
    return (
      <VStack gap={4} hAlign="stretch">
        {error && <Banner status="error" title={error} container="card" />}
        <Button
          label="Use your passkey"
          variant="primary"
          size="lg"
          isLoading={isLoading}
          onClick={signInWithPasskey}
        />
        <Button
          label={methods.totp ? 'Use a code instead' : 'Use a recovery code instead'}
          variant="ghost"
          onClick={() => showCode(true)}
          isDisabled={isLoading}
        />
        <Button label="Back to sign in" variant="ghost" onClick={() => onRestart()} isDisabled={isLoading} />
      </VStack>
    );
  }

  return (
    <form onSubmit={submit} noValidate>
      <VStack gap={4} hAlign="stretch">
        {error && <Banner status="error" title={error} container="card" />}
        <CodeField
          value={code}
          onChange={setCode}
          hasRecoveryCode
          isRecoveryOnly={!methods.totp}
          hasAutoFocus
          isDisabled={isLoading}
        />
        <Button label="Continue" type="submit" variant="primary" size="lg" isLoading={isLoading} />
        {hasPasskey && (
          <Button
            label="Use your passkey instead"
            variant="ghost"
            onClick={() => showCode(false)}
            isDisabled={isLoading}
          />
        )}
        <Button label="Back to sign in" variant="ghost" onClick={() => onRestart()} isDisabled={isLoading} />
      </VStack>
    </form>
  );
}

type PasskeyEnrollProps = RestartProps & {
  onEnrolled: (user: Me, recoveryCodes: string[]) => void;
  /** Sets up an authenticator app instead; a thrown error is shown. */
  onUseApp: () => Promise<void>;
};

/** Adds a passkey or security key, which the account must use, before signing in. */
export function PasskeyEnrollStep({onEnrolled, onUseApp, onRestart}: PasskeyEnrollProps) {
  const [name, setName] = useState(DEFAULT_PASSKEY_NAME);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState<'passkey' | 'app' | null>(null);

  const run = async (kind: 'passkey' | 'app', action: () => Promise<void>) => {
    setError('');
    setBusy(kind);
    try {
      await action();
    } catch (err) {
      if (isSignInExpired(err)) {
        onRestart(errorMessage(err));
        return;
      }
      setError(errorMessage(err));
    }
    setBusy(null);
  };

  const add = (event: FormEvent) => {
    event.preventDefault();
    if (isPasskeyNameTooLong(name)) return;
    void run('passkey', async () => {
      const added = await createPasskey(api.loginPasskeyRegisterStart, (ceremonyId, credential) =>
        api.loginPasskeyRegisterFinish(ceremonyId, name.trim(), credential),
      );
      if (added === null) return;
      const {recoveryCodes, ...user} = added;
      onEnrolled(user, recoveryCodes);
    });
  };

  return (
    <form onSubmit={add} noValidate>
      <VStack gap={4} hAlign="stretch">
        {error && <Banner status="error" title={error} container="card" />}
        <PasskeyNameField value={name} onChange={setName} isDisabled={busy !== null} size="lg" />
        <Button
          label="Add a passkey and sign in"
          type="submit"
          variant="primary"
          size="lg"
          isLoading={busy === 'passkey'}
          isDisabled={busy === 'app'}
        />
        <Divider label="or" />
        <Button
          label="Use an authenticator app"
          variant="secondary"
          size="lg"
          isLoading={busy === 'app'}
          isDisabled={busy === 'passkey'}
          onClick={() => void run('app', onUseApp)}
        />
        <Button
          label="Back to sign in"
          variant="ghost"
          onClick={() => onRestart()}
          isDisabled={busy !== null}
        />
      </VStack>
    </form>
  );
}

type EnrollProps = RestartProps & {
  setup: TotpSetup;
  onEnrolled: (user: Me, recoveryCodes: string[]) => void;
};

/** Sets up two-step sign-in, which the account must use, before signing in. */
export function EnrollStep({setup, onEnrolled, onRestart}: EnrollProps) {
  const [code, setCode] = useState('');
  const [error, setError] = useState('');
  const [isLoading, setIsLoading] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    if (!code.trim()) {
      setError('Enter the code from your authenticator app.');
      return;
    }
    setIsLoading(true);
    try {
      const {recoveryCodes, ...user} = await api.loginTotpConfirm(code.trim());
      onEnrolled(user, recoveryCodes);
    } catch (err) {
      if (isSignInExpired(err)) {
        onRestart(errorMessage(err));
        return;
      }
      setError(errorMessage(err));
      setIsLoading(false);
    }
  };

  return (
    <form onSubmit={submit} noValidate>
      <VStack gap={4} hAlign="stretch">
        {error && <Banner status="error" title={error} container="card" />}
        <TotpSetupFields setup={setup} code={code} onCodeChange={setCode} />
        <Button label="Turn on and sign in" type="submit" variant="primary" size="lg" isLoading={isLoading} />
        <Button label="Back to sign in" variant="ghost" onClick={() => onRestart()} />
      </VStack>
    </form>
  );
}

type CodesProps = {
  codes: string[];
  username: string;
  onContinue: () => void;
};

/** The first recovery codes, before going on into the app. */
export function RecoveryCodesStep({codes, username, onContinue}: CodesProps) {
  return (
    <VStack gap={4} hAlign="stretch">
      <RecoveryCodesView codes={codes} account={username} />
      <Button label="I saved them, continue" variant="primary" size="lg" onClick={onContinue} />
    </VStack>
  );
}
