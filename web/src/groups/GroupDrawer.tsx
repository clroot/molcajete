import {useCallback} from 'react';
import {api, type ConnectionSummary, type Folder, type GroupDetail, type User} from '../api';
import {FormDrawer, FormDrawerLayout} from '../shell/FormDrawer';
import AsyncContent from '../shell/AsyncContent';
import type {DrawerState} from '../shell/drawerState';
import {useApiData} from '../useApiData';
import {useT} from '../i18n';
import GroupFormView, {type GroupFormValues} from './GroupFormView';

type Props = {
  state: DrawerState;
  onClose: () => void;
  onSaved: (group: GroupDetail) => void;
};

const NEW_GROUP: GroupFormValues = {
  name: '',
  role: 'user',
  mfaRequired: false,
  members: [],
  connections: [],
  folders: [],
};

export type GroupChoices = {users: User[]; connections: ConnectionSummary[]; folders: Folder[]};

type Loaded = {values: GroupFormValues; choices: GroupChoices};

/** Creates a group, or edits one; the form mounts once its data has loaded. */
export default function GroupDrawer({state, onClose, onSaved}: Props) {
  const t = useT();
  const groupId = state.mode === 'edit' ? state.id : null;
  return (
    <FormDrawer
      isOpen={state.mode !== 'closed'}
      title={t('groups.drawer.label')}
      width={480}
      onClose={onClose}>
      {state.mode !== 'closed' && (
        <LoadedGroupForm key={groupId ?? 'new'} groupId={groupId} onClose={onClose} onSaved={onSaved} />
      )}
    </FormDrawer>
  );
}

type LoadedGroupFormProps = {
  /** null for a new group. */
  groupId: string | null;
  onClose: () => void;
  onSaved: (group: GroupDetail) => void;
};

function LoadedGroupForm({groupId, onClose, onSaved}: LoadedGroupFormProps) {
  const t = useT();
  const load = useCallback(async (): Promise<Loaded> => {
    const [group, users, connections, folders] = await Promise.all([
      groupId === null ? null : api.group(groupId),
      api.users(),
      api.connections(),
      api.folders(),
    ]);
    const values = group
      ? {
          name: group.name,
          role: group.role,
          mfaRequired: group.mfaRequired,
          members: group.members,
          connections: group.connections,
          folders: group.folders,
        }
      : NEW_GROUP;
    return {values, choices: {users, connections, folders}};
  }, [groupId]);
  const data = useApiData(load);
  const title = groupId === null ? t('groups.drawer.newTitle') : t('groups.drawer.editTitle');

  if (data.status !== 'ready') {
    return (
      <FormDrawerLayout title={title} onClose={onClose}>
        <AsyncContent data={data} errorTitle={t('groups.drawer.loadError')}>
          {() => null}
        </AsyncContent>
      </FormDrawerLayout>
    );
  }
  return (
    <GroupFormView
      groupId={groupId}
      title={title}
      initial={data.data.values}
      choices={data.data.choices}
      onClose={onClose}
      onSaved={onSaved}
    />
  );
}
