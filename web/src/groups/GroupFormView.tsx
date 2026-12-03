import {useState, type FormEvent} from 'react';
import {VStack} from '@astryxdesign/core/Stack';
import {TextInput} from '@astryxdesign/core/TextInput';
import {Switch} from '@astryxdesign/core/Switch';
import {Selector} from '@astryxdesign/core/Selector';
import {MultiSelector} from '@astryxdesign/core/MultiSelector';
import {Banner} from '@astryxdesign/core/Banner';
import {Divider} from '@astryxdesign/core/Divider';
import {Text} from '@astryxdesign/core/Text';
import {api, errorMessage, type GroupDetail, type Role} from '../api';
import {useT} from '../i18n';
import {FormActions, FormDrawerLayout} from '../shell/FormDrawer';
import {getRoles} from '../access/roles';
import GrantFields from '../access/GrantFields';
import type {GroupChoices} from './GroupDrawer';

const FORM_ID = 'group-form';

export type GroupFormValues = {
  name: string;
  role: Role;
  /** Members must use two-step sign-in. */
  mfaRequired: boolean;
  /** Ids of the members. */
  members: string[];
  /** Ids of the connections granted. */
  connections: string[];
  /** Ids of the folders granted. */
  folders: string[];
};

type Props = {
  /** null for a new group. */
  groupId: string | null;
  title: string;
  initial: GroupFormValues;
  choices: GroupChoices;
  onClose: () => void;
  onSaved: (group: GroupDetail) => void;
};

export default function GroupFormView({groupId, title, initial, choices, onClose, onSaved}: Props) {
  const t = useT();
  const isNew = groupId === null;
  const [values, setValues] = useState(initial);
  const [isSaving, setIsSaving] = useState(false);
  const [error, setError] = useState('');
  const update = (patch: Partial<GroupFormValues>) => setValues(v => ({...v, ...patch}));

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (!values.name.trim()) {
      setError(t('groups.form.missingName'));
      return;
    }
    setError('');
    setIsSaving(true);
    const input = {...values, name: values.name.trim()};
    try {
      onSaved(isNew ? await api.createGroup(input) : await api.updateGroup(groupId, input));
    } catch (err) {
      setError(errorMessage(err));
      setIsSaving(false);
    }
  };

  return (
    <FormDrawerLayout
      title={title}
      onClose={onClose}
      footer={
        <FormActions
          formId={FORM_ID}
          submitLabel={isNew ? t('groups.form.createSubmit') : t('common.save')}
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
              value={values.name}
              onChange={name => update({name})}
              autoComplete="off"
              hasAutoFocus={isNew}
              isRequired
            />
            <Selector
              label={t('common.role')}
              description={t('groups.form.roleDescription')}
              value={values.role}
              onChange={role => role && update({role: role as Role})}
              options={getRoles(t)}
            />
            <MultiSelector
              label={t('groups.page.members')}
              value={values.members}
              onChange={members => update({members})}
              options={choices.users.map(u => ({value: u.id, label: u.username}))}
              triggerDisplay="badges"
              placeholder={t('groups.form.noMembers')}
              hasSearch
              searchPlaceholder={t('groups.form.searchUsers')}
            />
            <Switch
              label={t('groups.form.mfaLabel')}
              description={t('groups.form.mfaDescription')}
              value={values.mfaRequired}
              onChange={mfaRequired => update({mfaRequired})}
            />
          </VStack>

          <Divider />

          {values.role === 'user' ? (
            <GrantFields
              description={t('groups.form.grantDescription')}
              grants={values}
              folders={choices.folders}
              connections={choices.connections}
              onChange={({connections, folders}) => update({connections, folders})}
            />
          ) : (
            <Text color="secondary">{t('roles.managersAndAdminsAll')}</Text>
          )}
        </VStack>
      </form>
    </FormDrawerLayout>
  );
}
