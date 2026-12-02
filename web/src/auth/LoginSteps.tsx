// The steps of a password sign-in after the password, for accounts with
// two-step sign-in.
import {useState, type FormEvent} from 'react';
import {VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Banner} from '@astryxdesign/core/Banner';
import {api, errorMessage, type Me, type TotpSetup} from '../api';
import {isSignInExpired} from './mfa';
import CodeField from './CodeField';
import TotpSetupFields from './TotpSetupFields';
import RecoveryCodesView from './RecoveryCodesView';

type RestartProps = {
  /** Back to the password form, with why when the sign-in expired. */
  onRestart: (error?: string) => void;
};

/** Asks for a code from the authenticator app, or a recovery code. */
export function VerifyStep({onSignedIn, onRestart}: RestartProps & {onSignedIn: (user: Me) => void}) {
  const [code, setCode] = useState('');
  const [error, setError] = useState('');
  const [isLoading, setIsLoading] = useState(false);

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

  return (
    <form onSubmit={submit} noValidate>
      <VStack gap={4} hAlign="stretch">
        {error && <Banner status="error" title={error} container="card" />}
        <CodeField value={code} onChange={setCode} hasRecoveryCode hasAutoFocus />
        <Button label="Continue" type="submit" variant="primary" size="lg" isLoading={isLoading} />
        <Button label="Back to sign in" variant="ghost" onClick={() => onRestart()} />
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
