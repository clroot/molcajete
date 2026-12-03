import {useState, type FormEvent} from 'react';
import {VStack} from '@astryxdesign/core/Stack';
import {TextInput} from '@astryxdesign/core/TextInput';
import {Selector} from '@astryxdesign/core/Selector';
import {Banner} from '@astryxdesign/core/Banner';
import {Divider} from '@astryxdesign/core/Divider';
import {Heading} from '@astryxdesign/core/Heading';
import {Switch} from '@astryxdesign/core/Switch';
import {api, errorMessage, type Connection, type Folder} from '../api';
import {useT} from '../i18n';
import {isTerminal} from '../session/terminal';
import {FormActions, FormDrawerLayout} from '../shell/FormDrawer';
import {getProtocols, protocolInfo, type ParameterField} from './protocols';
import {
  changeProtocol,
  clearSecret,
  keepSecret,
  secretState,
  slugify,
  toConnection,
  type ConnectionForm,
} from './connectionForm';
import ParameterInput, {type StoredSecret} from './ParameterInput';
import AdvancedSettings from './AdvancedSettings';
import {folderOptions} from './tree';
import RecordingSettings from './RecordingSettings';
import RdpClientSettings from './RdpClientSettings';
import JumpHostSettings from './JumpHostSettings';
import FileTransferSettings from './FileTransferSettings';
import {fileTransferSwitch} from './fileTransfer';

const FORM_ID = 'connection-form';

type Props = {
  isNew: boolean;
  initial: ConnectionForm;
  folders: Folder[];
  onClose: () => void;
  onSaved: (connection: Connection) => void;
};

export default function ConnectionFormView({isNew, initial, folders, onClose, onSaved}: Props) {
  const t = useT();
  const [form, setForm] = useState(initial);
  const [isIdEdited, setIsIdEdited] = useState(false);
  const [isSaving, setIsSaving] = useState(false);
  const [error, setError] = useState('');

  const update = (patch: Partial<ConnectionForm>) => setForm(f => ({...f, ...patch}));
  // A new connection's id follows its name until the id is edited by hand.
  const changeName = (name: string) => update(isNew && !isIdEdited ? {name, id: slugify(name)} : {name});
  const protocols = getProtocols(t);
  const protocol = protocolInfo(form.protocol, t);
  const visualEffects = protocol.fields.filter(field => field.section === 'visual-effects');
  const storedSecret = (name: string): StoredSecret | undefined => {
    const state = secretState(form, name);
    if (state === 'none') return undefined;
    return {
      state,
      onClear: () => setForm(f => clearSecret(f, name)),
      onKeep: () => setForm(f => keepSecret(f, name)),
    };
  };
  const parameterInput = (field: ParameterField) => (
    <ParameterInput
      key={`${form.protocol}:${field.name}`}
      field={field}
      value={form.fields[field.name] ?? ''}
      onChange={value => update({fields: {...form.fields, [field.name]: value}})}
      secret={storedSecret(field.name)}
    />
  );

  const save = async (event: FormEvent) => {
    event.preventDefault();
    const result = toConnection(form, t);
    if (!result.ok) {
      setError(result.reason);
      return;
    }
    setError('');
    setIsSaving(true);
    try {
      const request = isNew ? api.createConnection : api.updateConnection;
      onSaved(await request(result.connection));
    } catch (err) {
      setError(errorMessage(err));
      setIsSaving(false);
    }
  };

  return (
    <FormDrawerLayout
      title={isNew ? t('connections.drawer.newTitle') : t('connections.drawer.editTitle')}
      subtitle={isNew ? undefined : form.id}
      onClose={onClose}
      footer={
        <FormActions
          formId={FORM_ID}
          submitLabel={isNew ? t('connections.drawer.createSubmit') : t('common.save')}
          isSaving={isSaving}
          onCancel={onClose}
        />
      }>
      <form id={FORM_ID} onSubmit={save} noValidate>
        <VStack gap={5}>
          {error && <Banner status="error" title={error} />}

          <VStack gap={4}>
            <TextInput
              label={t('common.name')}
              value={form.name}
              onChange={changeName}
              isRequired
              hasAutoFocus={isNew}
            />
            {isNew && (
              <TextInput
                label={t('connections.form.idLabel')}
                description={t('connections.form.idDescription')}
                value={form.id}
                onChange={id => {
                  setIsIdEdited(true);
                  update({id});
                }}
                autoCapitalize="none"
                hasSpellCheck={false}
                isRequired
              />
            )}
            <Selector
              label={t('connections.form.protocolLabel')}
              value={form.protocol}
              onChange={value => value && setForm(f => changeProtocol(f, value, isNew))}
              options={protocols.map(p => ({value: p.value, label: p.label}))}
            />
            {isNew && folders.length > 0 && (
              <Selector
                label={t('connections.form.folderLabel')}
                description={t('connections.form.folderDescription')}
                value={form.parentId}
                onChange={value => update({parentId: value ?? ''})}
                options={[{value: '', label: t('connections.form.topLevel')}, ...folderOptions(folders)]}
                hasSearch
                searchPlaceholder={t('access.searchFolders')}
              />
            )}
          </VStack>

          <Divider />

          <VStack gap={4}>
            <Heading level={3}>{t('connections.form.protocolSettings', {protocol: protocol.label})}</Heading>
            {protocol.fields.filter(field => !field.section).map(parameterInput)}
          </VStack>

          <Divider />

          {visualEffects.length > 0 && (
            <>
              <VStack gap={4}>
                <Heading level={3}>{t('connections.form.visualEffects')}</Heading>
                {visualEffects.map(parameterInput)}
              </VStack>
              <Divider />
            </>
          )}

          <VStack gap={4}>
            <Heading level={3}>{t('connections.form.clipboardAndInput')}</Heading>
            {protocol.fields.filter(field => field.section === 'input').map(parameterInput)}
            {!isTerminal(form.protocol) && (
              <Switch
                label={t('connections.form.desktopKeyBarLabel')}
                description={t('connections.form.desktopKeyBarDescription')}
                value={form.desktopKeyBar}
                onChange={desktopKeyBar => update({desktopKeyBar})}
              />
            )}
          </VStack>

          <Divider />

          {fileTransferSwitch(form.protocol) && (
            <>
              <FileTransferSettings
                protocol={form.protocol}
                fields={form.fields}
                onChange={(name, value) => update({fields: {...form.fields, [name]: value}})}
              />
              <Divider />
            </>
          )}

          <JumpHostSettings
            fields={form.fields}
            onChange={(name, value) => update({fields: {...form.fields, [name]: value}})}
            storedSecret={storedSecret}
          />

          <Divider />

          {form.protocol === 'rdp' && (
            <>
              <RdpClientSettings
                rdpClient={form.rdpClient}
                isRecorded={form.recording.record}
                onChange={rdpClient => update({rdpClient})}
              />
              <Divider />
            </>
          )}

          <RecordingSettings recording={form.recording} onChange={recording => update({recording})} />

          <Divider />

          <AdvancedSettings form={form} onChange={update} storedSecret={storedSecret} />
        </VStack>
      </form>
    </FormDrawerLayout>
  );
}
