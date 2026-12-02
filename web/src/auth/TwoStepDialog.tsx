// The signed-in user's own two-step sign-in: passkeys and security keys,
// the authenticator app, and recovery codes.
import {useCallback, useId, useState, type FormEvent, type ReactNode} from 'react';
import {Dialog, DialogHeader} from '@astryxdesign/core/Dialog';
import {Layout, LayoutContent, LayoutFooter} from '@astryxdesign/core/Layout';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Banner} from '@astryxdesign/core/Banner';
import {Divider} from '@astryxdesign/core/Divider';
import {List, ListItem} from '@astryxdesign/core/List';
import {Text} from '@astryxdesign/core/Text';
import {useToast} from '@astryxdesign/core/Toast';
import {api, errorMessage, type Passkey, type TotpSetup, type TotpStatus} from '../api';
import {useApiData} from '../useApiData';
import AsyncContent from '../shell/AsyncContent';
import {
  DEFAULT_PASSKEY_NAME,
  hasFewRecoveryCodes,
  isLastPasskey,
  isPasskeyNameTooLong,
  isTwoStepOn,
} from './mfa';
import {canUsePasskeys, createPasskey} from './passkey';
import CodeField from './CodeField';
import PasskeyNameField from './PasskeyNameField';
import PasskeyDescription from './PasskeyDescription';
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
  | {name: 'disable'; hasPasskeys: boolean}
  | {name: 'newCodes'; hasApp: boolean}
  | {name: 'codes'; codes: string[]}
  | {name: 'addPasskey'}
  | {name: 'removePasskey'; passkey: Passkey; isLast: boolean};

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
  /** New recovery codes to show once, or back to the status when there are none. */
  const showCodes = (codes: string[], toast: string) => {
    if (codes.length > 0) {
      setView({name: 'codes', codes});
    } else {
      showToast({body: toast});
      back();
    }
  };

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
          onDone={codes => showCodes(codes, 'The authenticator app is on.')}
        />
      );
    case 'disable':
      return (
        <CodeView
          description={
            view.hasPasskeys
              ? 'Enter a code to turn off the authenticator app. After your password, you then use your passkey.'
              : 'Enter a code to turn off two-step sign-in. You will sign in with your password only.'
          }
          submitLabel="Turn off"
          isDestructive
          onCancel={back}
          onClose={onClose}
          onSubmit={async code => {
            await api.totpDisable(code);
            showToast({
              body: view.hasPasskeys ? 'The authenticator app is off.' : 'Two-step sign-in is off.',
            });
            back();
          }}
        />
      );
    case 'newCodes':
      return (
        <CodeView
          description={
            view.hasApp
              ? 'Enter a code to make new recovery codes. The ones you have now stop working.'
              : 'Enter one of your recovery codes to make new ones. The ones you have now stop working.'
          }
          isRecoveryOnly={!view.hasApp}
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
    case 'addPasskey':
      return (
        <AddPasskeyView
          onCancel={back}
          onClose={onClose}
          onDone={codes => showCodes(codes, 'Added the passkey.')}
        />
      );
    case 'removePasskey': {
      const remove = async (code?: string) => {
        await api.removePasskey(view.passkey.id, code);
        showToast({body: `Removed ${view.passkey.name}.`});
        back();
      };
      return view.isLast ? (
        <CodeView
          description={`Enter one of your recovery codes to remove ${view.passkey.name}. It is your last passkey, so two-step sign-in turns off and you sign in with your password only.`}
          isRecoveryOnly
          submitLabel="Remove"
          isDestructive
          onCancel={back}
          onClose={onClose}
          onSubmit={remove}
        />
      ) : (
        <ConfirmView
          description={`Remove ${view.passkey.name}? You can no longer sign in with it.`}
          submitLabel="Remove"
          onCancel={back}
          onClose={onClose}
          onSubmit={() => remove()}
        />
      );
    }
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

type Loaded = {status: TotpStatus; passkeys: Passkey[]};

function StatusView({onClose, onSetup, onView}: StatusProps) {
  const load = useCallback(async (): Promise<Loaded> => {
    const [status, passkeys] = await Promise.all([api.totpStatus(), api.passkeys()]);
    return {status, passkeys};
  }, []);
  const data = useApiData(load);
  const [isStarting, setIsStarting] = useState(false);
  const [error, setError] = useState('');

  const setUpApp = async () => {
    setError('');
    setIsStarting(true);
    try {
      onSetup(await api.totpSetup());
    } catch (err) {
      setError(errorMessage(err));
      setIsStarting(false);
    }
  };

  return (
    <Frame
      onClose={onClose}
      content={
        <VStack gap={4}>
          {error && <Banner status="error" title={error} />}
          <AsyncContent data={data} errorTitle="Could not load two-step sign-in">
            {loaded => (
              <StatusDetails {...loaded} isStarting={isStarting} onSetUpApp={setUpApp} onView={onView} />
            )}
          </AsyncContent>
        </VStack>
      }
      footer={<Button label="Close" variant="primary" onClick={onClose} />}
    />
  );
}

type DetailsProps = Loaded & {
  isStarting: boolean;
  onSetUpApp: () => void;
  onView: (view: View) => void;
};

function StatusDetails({status, passkeys, isStarting, onSetUpApp, onView}: DetailsProps) {
  const isOn = isTwoStepOn(status);
  const hasPasskeys = status.passkeyCount > 0;
  const isLast = isLastPasskey(status);
  // The last passkey of an account that must use two-step sign-in stays.
  const canRemove = !(isLast && status.required);
  const canAdd = status.passkeysHere && canUsePasskeys();
  const left = status.recoveryCodesLeft;

  return (
    <VStack gap={5}>
      <VStack gap={2}>
        <Text>{summary(status)}</Text>
        {status.required && (
          <Text color="secondary">Your administrator requires two-step sign-in for your account.</Text>
        )}
      </VStack>

      <Divider />

      <VStack gap={3}>
        <VStack gap={1}>
          <Text weight="medium">Passkeys and security keys</Text>
          <Text color="secondary">
            Use your fingerprint, face or screen lock, your phone, or a security key after your password. You
            can also sign in with a passkey alone.
          </Text>
        </VStack>
        {passkeys.length > 0 && (
          <List density="compact" edge="flush" hasDividers>
            {passkeys.map(passkey => (
              <ListItem
                key={passkey.id}
                itemKey={passkey.id}
                label={passkey.name}
                description={<PasskeyDescription passkey={passkey} />}
                endContent={
                  canRemove && (
                    <Button
                      label="Remove"
                      size="sm"
                      onClick={() => onView({name: 'removePasskey', passkey, isLast})}
                    />
                  )
                }
              />
            ))}
          </List>
        )}
        {!canRemove && (
          <Text color="secondary">
            To remove your passkey, add another one or set up an authenticator app first.
          </Text>
        )}
        {canAdd ? (
          <HStack>
            <Button label="Add a passkey" onClick={() => onView({name: 'addPasskey'})} />
          </HStack>
        ) : (
          <Text color="secondary">
            {status.passkeysHere
              ? 'This browser cannot add a passkey.'
              : 'Passkeys cannot be added at this address. Open this site at its main address to add one.'}
          </Text>
        )}
      </VStack>

      <Divider />

      <VStack gap={3}>
        <VStack gap={1}>
          <Text weight="medium">Authenticator app</Text>
          <Text color="secondary">
            {status.enabled
              ? 'On: you can enter a code from the app on your phone after your password.'
              : 'Off. Set it up to enter a code from an app on your phone after your password.'}
          </Text>
        </VStack>
        <HStack gap={2} wrap="wrap">
          {!status.enabled ? (
            <Button label="Set up" isLoading={isStarting} onClick={onSetUpApp} />
          ) : (
            (!status.required || hasPasskeys) && (
              <Button
                label="Turn off"
                variant="destructive"
                onClick={() => onView({name: 'disable', hasPasskeys})}
              />
            )
          )}
        </HStack>
      </VStack>

      {isOn && (
        <>
          <Divider />
          <VStack gap={3}>
            <Text weight="medium">Recovery codes</Text>
            {hasFewRecoveryCodes(left) ? (
              <Banner
                status="warning"
                title={
                  left === 0 ? 'You have no recovery codes left' : `Only ${recoveryCodesLeft(left)} left`
                }
                description="Make new ones so you can still sign in if you lose your phone or your passkey."
              />
            ) : (
              <Text color="secondary">{recoveryCodesLeft(left)} left.</Text>
            )}
            <HStack>
              <Button
                label="New recovery codes"
                onClick={() => onView({name: 'newCodes', hasApp: status.enabled})}
              />
            </HStack>
          </VStack>
        </>
      )}
    </VStack>
  );
}

function summary(status: TotpStatus): string {
  const hasPasskeys = status.passkeyCount > 0;
  if (status.enabled && hasPasskeys)
    return 'Two-step sign-in is on. After your password, you use a passkey or a code from your authenticator app.';
  if (hasPasskeys) return 'Two-step sign-in is on. After your password, you use a passkey.';
  if (status.enabled)
    return 'Two-step sign-in is on. After your password, you enter a code from your authenticator app.';
  return 'Two-step sign-in is off. Add a passkey or set up an authenticator app, so your password alone cannot open your account.';
}

function recoveryCodesLeft(count: number) {
  return count === 1 ? '1 recovery code' : `${count} recovery codes`;
}

type ActionFormProps = {
  submitLabel: string;
  isDestructive?: boolean;
  onCancel: () => void;
  onClose: () => void;
  /** Checks the form before saving: what is wrong, or `''`. */
  check?: () => string;
  /** Saves; a thrown error is shown and the form stays, and so does `false`. */
  onSubmit: () => Promise<void | boolean>;
  children: (isSaving: boolean) => ReactNode;
};

/** A form in the dialog that shows what the gateway says is wrong with it. */
function ActionForm({
  submitLabel,
  isDestructive,
  onCancel,
  onClose,
  check,
  onSubmit,
  children,
}: ActionFormProps) {
  const formId = useId();
  const [error, setError] = useState('');
  const [isSaving, setIsSaving] = useState(false);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const problem = check?.() ?? '';
    setError(problem);
    if (problem) return;
    setIsSaving(true);
    try {
      if ((await onSubmit()) === false) setIsSaving(false);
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
            {children(isSaving)}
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

type CodeFormProps = Omit<ActionFormProps, 'check' | 'onSubmit' | 'children'> & {
  /** Takes the code; a thrown error is shown and the form stays. */
  onSubmit: (code: string) => Promise<void>;
  children: (code: string, setCode: (code: string) => void, isSaving: boolean) => ReactNode;
};

/** A form that ends with a code. */
function CodeForm({onSubmit, children, ...props}: CodeFormProps) {
  const [code, setCode] = useState('');
  return (
    <ActionForm
      {...props}
      check={() => (code.trim() ? '' : 'Enter the code.')}
      onSubmit={() => onSubmit(code.trim())}>
      {isSaving => children(code, setCode, isSaving)}
    </ActionForm>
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

type CodeViewProps = Omit<CodeFormProps, 'children'> & {
  description: string;
  /** The account has no authenticator app: a recovery code only. */
  isRecoveryOnly?: boolean;
};

/** Confirms a change with a code from the app, or a recovery code. */
function CodeView({description, isRecoveryOnly, ...props}: CodeViewProps) {
  return (
    <CodeForm {...props}>
      {(code, setCode, isSaving) => (
        <>
          <Text>{description}</Text>
          <CodeField
            value={code}
            onChange={setCode}
            hasRecoveryCode
            isRecoveryOnly={isRecoveryOnly}
            hasAutoFocus
            isDisabled={isSaving}
          />
        </>
      )}
    </CodeForm>
  );
}

type ConfirmProps = Omit<ActionFormProps, 'check' | 'children' | 'isDestructive'> & {description: string};

/** Asks before a change that needs no code. */
function ConfirmView({description, ...props}: ConfirmProps) {
  return (
    <ActionForm {...props} isDestructive>
      {() => <Text>{description}</Text>}
    </ActionForm>
  );
}

type AddPasskeyProps = {
  onCancel: () => void;
  onClose: () => void;
  /** The new recovery codes when it is the first second step; empty otherwise. */
  onDone: (recoveryCodes: string[]) => void;
};

function AddPasskeyView({onCancel, onClose, onDone}: AddPasskeyProps) {
  const [name, setName] = useState(DEFAULT_PASSKEY_NAME);
  return (
    <ActionForm
      submitLabel="Add"
      onCancel={onCancel}
      onClose={onClose}
      check={() => (isPasskeyNameTooLong(name) ? 'Choose a shorter name.' : '')}
      onSubmit={async () => {
        const added = await createPasskey(api.passkeyRegisterStart, (ceremonyId, credential) =>
          api.passkeyRegisterFinish(ceremonyId, name.trim(), credential),
        );
        if (added === null) return false;
        onDone(added.recoveryCodes);
      }}>
      {isSaving => (
        <>
          <Text>
            Your browser then asks where to keep the passkey: on this device, on your phone, or on a security
            key.
          </Text>
          <PasskeyNameField value={name} onChange={setName} isDisabled={isSaving} hasAutoFocus />
        </>
      )}
    </ActionForm>
  );
}
