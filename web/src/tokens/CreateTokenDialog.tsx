import {useState} from 'react';
import {TextInput} from '@astryxdesign/core/TextInput';
import {TextArea} from '@astryxdesign/core/TextArea';
import {Selector} from '@astryxdesign/core/Selector';
import {api, type CreatedApiToken} from '../api';
import {useT} from '../i18n';
import FormDialog from '../shell/FormDialog';
import {expiresAt, getLifetimes, parseAllowedIps} from './format';

type Props = {
  onClose: () => void;
  onCreated: (token: CreatedApiToken) => void;
};

/** A new token for the signed-in user. Mount it while open. */
export default function CreateTokenDialog({onClose, onCreated}: Props) {
  const t = useT();
  const [name, setName] = useState('');
  const [lifetime, setLifetime] = useState('90');
  const [allowedIps, setAllowedIps] = useState('');

  const create = async () => {
    if (!name.trim()) throw new Error(t('tokens.create.missingName'));
    const created = await api.createApiToken({
      name: name.trim(),
      expiresAt: expiresAt(lifetime),
      allowedIps: parseAllowedIps(allowedIps),
    });
    onCreated(created);
  };

  return (
    <FormDialog
      isOpen
      title={t('tokens.create.title')}
      subtitle={t('tokens.create.subtitle')}
      submitLabel={t('tokens.create.submit')}
      onClose={onClose}
      onSubmit={create}>
      <TextInput
        label={t('common.name')}
        description={t('tokens.create.nameDescription')}
        value={name}
        onChange={setName}
        isRequired
        hasAutoFocus
      />
      <Selector
        label={t('tokens.create.expiresAfter')}
        value={lifetime}
        onChange={value => value && setLifetime(value)}
        options={getLifetimes(t)}
      />
      <TextArea
        label={t('tokens.create.allowedAddresses')}
        description={t('tokens.create.allowedAddressesDescription')}
        placeholder={'10.0.0.0/8\n192.0.2.7'}
        value={allowedIps}
        onChange={setAllowedIps}
        isOptional
        hasSpellCheck={false}
      />
    </FormDialog>
  );
}
