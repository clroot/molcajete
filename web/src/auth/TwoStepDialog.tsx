// The signed-in user's own two-step sign-in: turn it on or off, and make
// new recovery codes.
import {useId, useState, type FormEvent, type ReactNode} from 'react';
import {Dialog, DialogHeader} from '@astryxdesign/core/Dialog';
import {Layout, LayoutContent, LayoutFooter} from '@astryxdesign/core/Layout';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Banner} from '@astryxdesign/core/Banner';
import {Text} from '@astryxdesign/core/Text';
import {useToast} from '@astryxdesign/core/Toast';
import {api, errorMessage, type TotpSetup, type TotpStatus} from '../api';
import {useApiData} from '../useApiData';
import AsyncContent from '../shell/AsyncContent';
import {hasFewRecoveryCodes} from './mfa';
import CodeField from './CodeField';
import TotpSetupFields from './TotpSetupFields';
import RecoveryCodesView from './RecoveryCodesView';

type Props = {
  isOpen: boolean;
  onOpenChange: (isOpen: boolean) => void;
  /** The signed-in user's name, for the recovery codes file. */
  username: string;
};

type View =
  | {name: 'status'}
  | {name: 'setup'; setup: TotpSetup}
  | {name: 'disable'}
  | {name: 'newCodes'}
  | {name: 'codes'; codes: string[]};

const STATUS: View = {name: 'status'};

export default function TwoStepDialog({isOpen, onOpenChange, username}: Props) {
  return (
    <Dialog isOpen={isOpen} onOpenChange={onOpenChange} purpose="form" width={480}>
      {isOpen && <TwoStepContent username={username} onClose={() => onOpenChange(false)} />}
    </Dialog>
  );
}

function TwoStepContent({username, onClose}: {username: string; onClose: () => void}) {
  const [view, setView] = useState<View>(STATUS);
  const showToast = useToast();
  const back = () => setView(STATUS);

  switch (view.name) {
    case 'status':
      return (
        <StatusView onClose={onClose} onSetup={setup => setView({name: 'setup', setup})} onView={setView} />
      );
    case 'setup':
      return (
        <SetupView
          setup={view.setup}
          onCancel={back}
          onClose={onClose}
          onDone={codes => setView({name: 'codes', codes})}
        />
      );
    case 'disable':
      return (
        <CodeView
          description="Enter a code to turn off two-step sign-in. You will sign in with your password only."
          submitLabel="Turn off"
          isDestructive
          onCancel={back}
          onClose={onClose}
          onSubmit={async code => {
            await api.totpDisable(code);
            showToast({body: 'Two-step sign-in is off.'});
            back();
          }}
        />
      );
    case 'newCodes':
      return (
        <CodeView
          description="Enter a code to make new recovery codes. The ones you have now stop working."
          submitLabel="Make new codes"
          onCancel={back}
          onClose={onClose}
          onSubmit={async code => {
            const {recoveryCodes} = await api.newRecoveryCodes(code);
            setView({name: 'codes', codes: recoveryCodes});
          }}
        />
      );
    case 'codes':
      return (
        <Frame
          content={<RecoveryCodesView codes={view.codes} account={username} />}
          footer={<Button label="I saved them" variant="primary" onClick={back} />}
        />
      );
  }
}

/** The dialog's header, content and footer. */
function Frame({onClose, content, footer}: {onClose?: () => void; content: ReactNode; footer: ReactNode}) {
  return (
    <Layout
      height="auto"
      header={<DialogHeader title="Two-step sign-in" onOpenChange={onClose && (() => onClose())} />}
      content={<LayoutContent>{content}</LayoutContent>}
      footer={
        <LayoutFooter>
          <HStack gap={2} hAlign="end">
            {footer}
          </HStack>
        </LayoutFooter>
      }
    />
  );
}

type StatusProps = {
  onClose: () => void;
  onSetup: (setup: TotpSetup) => void;
  onView: (view: View) => void;
};

function StatusView({onClose, onSetup, onView}: StatusProps) {
  const status = useApiData(api.totpStatus);
  const [isStarting, setIsStarting] = useState(false);
  const [error, setError] = useState('');

  const turnOn = async () => {
    setError('');
    setIsStarting(true);
    try {
      onSetup(await api.totpSetup());
    } catch (err) {
      setError(errorMessage(err));
      setIsStarting(false);
    }
  };

  const isOff = status.status === 'ready' && !status.data.enabled;
  return (
    <Frame
      onClose={onClose}
      content={
        <VStack gap={4}>
          {error && <Banner status="error" title={error} />}
          <AsyncContent data={status} errorTitle="Could not load two-step sign-in">
            {data => <StatusDetails status={data} onView={onView} />}
          </AsyncContent>
        </VStack>
      }
      footer={
        <>
          <Button label="Close" variant={isOff ? 'secondary' : 'primary'} onClick={onClose} />
          {isOff && <Button label="Turn on" variant="primary" isLoading={isStarting} onClick={turnOn} />}
        </>
      }
    />
  );
}

function StatusDetails({status, onView}: {status: TotpStatus; onView: (view: View) => void}) {
  const required = status.required && (
    <Text color="secondary">Your administrator requires two-step sign-in for your account.</Text>
  );
  if (!status.enabled) {
    return (
      <VStack gap={3}>
        <Text>
          Two-step sign-in is off. Turn it on to enter a code from an authenticator app on your phone after
          your password, so your password alone cannot open your account.
        </Text>
        {required}
      </VStack>
    );
  }
  const left = status.recoveryCodesLeft;
  return (
    <VStack gap={4}>
      <Text>Two-step sign-in is on. After your password, you enter a code from your authenticator app.</Text>
      {hasFewRecoveryCodes(left) ? (
        <Banner
          status="warning"
          title={left === 0 ? 'You have no recovery codes left' : `Only ${recoveryCodesLeft(left)} left`}
          description="Make new ones so you can still sign in if you lose your phone."
        />
      ) : (
        <Text color="secondary">{recoveryCodesLeft(left)} left.</Text>
      )}
      {required}
      <HStack gap={2} wrap="wrap">
        <Button label="New recovery codes" onClick={() => onView({name: 'newCodes'})} />
        {!status.required && (
          <Button label="Turn off" variant="destructive" onClick={() => onView({name: 'disable'})} />
        )}
      </HStack>
    </VStack>
  );
}

function recoveryCodesLeft(count: number) {
  return count === 1 ? '1 recovery code' : `${count} recovery codes`;
}

type FormFrameProps = {
  submitLabel: string;
  isDestructive?: boolean;
  onCancel: () => void;
  onClose: () => void;
  /** Takes the code; a thrown error is shown and the form stays. */
  onSubmit: (code: string) => Promise<void>;
  children: (code: string, setCode: (code: string) => void, isSaving: boolean) => ReactNode;
};

/** A form that ends with a code, and shows what the gateway says is wrong with it. */
function CodeForm({submitLabel, isDestructive, onCancel, onClose, onSubmit, children}: FormFrameProps) {
  const formId = useId();
  const [code, setCode] = useState('');
  const [error, setError] = useState('');
  const [isSaving, setIsSaving] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    if (!code.trim()) {
      setError('Enter the code.');
      return;
    }
    setIsSaving(true);
    try {
      await onSubmit(code.trim());
    } catch (err) {
      setError(errorMessage(err));
      setIsSaving(false);
    }
  };

  return (
    <Frame
      onClose={onClose}
      content={
        <form id={formId} onSubmit={submit} noValidate>
          <VStack gap={4}>
            {error && <Banner status="error" title={error} />}
            {children(code, setCode, isSaving)}
          </VStack>
        </form>
      }
      footer={
        <>
          <Button label="Cancel" variant="secondary" onClick={onCancel} />
          <Button
            label={submitLabel}
            variant={isDestructive ? 'destructive' : 'primary'}
            type="submit"
            form={formId}
            isLoading={isSaving}
          />
        </>
      }
    />
  );
}

type SetupProps = {
  setup: TotpSetup;
  onCancel: () => void;
  onClose: () => void;
  onDone: (recoveryCodes: string[]) => void;
};

function SetupView({setup, onCancel, onClose, onDone}: SetupProps) {
  return (
    <CodeForm
      submitLabel="Turn on"
      onCancel={onCancel}
      onClose={onClose}
      onSubmit={async code => onDone((await api.totpConfirm(code)).recoveryCodes)}>
      {(code, setCode, isSaving) => (
        <TotpSetupFields setup={setup} code={code} onCodeChange={setCode} isDisabled={isSaving} />
      )}
    </CodeForm>
  );
}

type CodeViewProps = Omit<FormFrameProps, 'children'> & {description: string};

/** Confirms a change with a code from the app, or a recovery code. */
function CodeView({description, ...props}: CodeViewProps) {
  return (
    <CodeForm {...props}>
      {(code, setCode, isSaving) => (
        <>
          <Text>{description}</Text>
          <CodeField value={code} onChange={setCode} hasRecoveryCode hasAutoFocus isDisabled={isSaving} />
        </>
      )}
    </CodeForm>
  );
}
