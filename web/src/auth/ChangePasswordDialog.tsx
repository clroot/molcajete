import {useState, type FormEvent} from 'react';
import {Dialog, DialogHeader} from '@astryxdesign/core/Dialog';
import {Layout, LayoutContent, LayoutFooter} from '@astryxdesign/core/Layout';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {TextInput} from '@astryxdesign/core/TextInput';
import {Button} from '@astryxdesign/core/Button';
import {Banner} from '@astryxdesign/core/Banner';
import {useToast} from '@astryxdesign/core/Toast';
import {api, errorMessage} from '../api';
import {useT} from '../i18n';
import {MIN_PASSWORD_LENGTH, passwordRule} from './password';

type Props = {
  isOpen: boolean;
  onOpenChange: (isOpen: boolean) => void;
  /** The server ended every session; sign in again. */
  onChanged: () => void;
};

export default function ChangePasswordDialog({isOpen, onOpenChange, onChanged}: Props) {
  const t = useT();
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [confirm, setConfirm] = useState('');
  const [error, setError] = useState('');
  const [isSaving, setIsSaving] = useState(false);
  const showToast = useToast();

  const close = (open: boolean) => {
    if (!open) {
      setCurrent('');
      setNext('');
      setConfirm('');
      setError('');
    }
    onOpenChange(open);
  };

  const mismatch = confirm !== '' && confirm !== next;
  const canSubmit = current !== '' && next.length >= MIN_PASSWORD_LENGTH && confirm === next;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!canSubmit) return;
    setIsSaving(true);
    setError('');
    try {
      await api.changePassword(current, next);
      close(false);
      // Changing the password ends every session, this one included.
      showToast({body: t('auth.password.changedToast')});
      onChanged();
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setIsSaving(false);
    }
  };

  return (
    <Dialog isOpen={isOpen} onOpenChange={close} purpose="form" width={440}>
      <form onSubmit={submit}>
        <Layout
          height="auto"
          header={<DialogHeader title={t('auth.password.changeTitle')} onOpenChange={close} />}
          content={
            <LayoutContent>
              <VStack gap={4}>
                {error && <Banner status="error" title={error} />}
                <TextInput
                  label={t('auth.password.current')}
                  type="password"
                  value={current}
                  onChange={setCurrent}
                  autoComplete="current-password"
                  isRequired
                />
                <TextInput
                  label={t('auth.password.new')}
                  type="password"
                  value={next}
                  onChange={setNext}
                  autoComplete="new-password"
                  description={t('auth.password.newDescription', {rule: passwordRule(t)})}
                  isRequired
                />
                <TextInput
                  label={t('auth.password.confirm')}
                  type="password"
                  value={confirm}
                  onChange={setConfirm}
                  autoComplete="new-password"
                  status={mismatch ? {type: 'error', message: t('auth.password.mismatch')} : undefined}
                  isRequired
                />
              </VStack>
            </LayoutContent>
          }
          footer={
            <LayoutFooter>
              <HStack gap={2} hAlign="end">
                <Button label={t('common.cancel')} variant="secondary" onClick={() => close(false)} />
                <Button
                  label={t('auth.password.changeTitle')}
                  variant="primary"
                  type="submit"
                  isLoading={isSaving}
                  isDisabled={!canSubmit}
                />
              </HStack>
            </LayoutFooter>
          }
        />
      </form>
    </Dialog>
  );
}
