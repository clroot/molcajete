import {useCallback} from 'react';
import {api, type ConnectionSummary, type Folder, type Group, type UserDetail} from '../api';
import {FormDrawer, FormDrawerLayout} from '../shell/FormDrawer';
import AsyncContent from '../shell/AsyncContent';
import type {DrawerState} from '../shell/drawerState';
import {useApiData} from '../useApiData';
import {useT} from '../i18n';
import UserFormView, {type UserFormValues} from './UserFormView';

type Props = {
  state: DrawerState;
  currentUserId: string;
  onClose: () => void;
  onSaved: (user: UserDetail) => void;
  /** A user's two-step sign-in changed. */
  onTwoStepChange: () => void;
};

const NEW_USER: UserFormValues = {
  username: '',
  role: 'user',
  disabled: false,
  groups: [],
  connections: [],
  folders: [],
};

export type Choices = {connections: ConnectionSummary[]; folders: Folder[]; groups: Group[]};

type Loaded = {values: UserFormValues; choices: Choices; totpEnabled: boolean; hasPassword: boolean};

/** Creates a user, or edits one; the form mounts once its data has loaded. */
export default function UserDrawer({state, currentUserId, onClose, onSaved, onTwoStepChange}: Props) {
  const t = useT();
  const userId = state.mode === 'edit' ? state.id : null;
  return (
    <FormDrawer
      isOpen={state.mode !== 'closed'}
      title={t('users.drawer.label')}
      width={480}
      onClose={onClose}>
      {state.mode !== 'closed' && (
        <LoadedUserForm
          key={userId ?? 'new'}
          userId={userId}
          isSelf={userId === currentUserId}
          onClose={onClose}
          onSaved={onSaved}
          onTwoStepChange={onTwoStepChange}
        />
      )}
    </FormDrawer>
  );
}

type LoadedUserFormProps = {
  /** null for a new user. */
  userId: string | null;
  isSelf: boolean;
  onClose: () => void;
  onSaved: (user: UserDetail) => void;
  onTwoStepChange: () => void;
};

function LoadedUserForm({userId, isSelf, onClose, onSaved, onTwoStepChange}: LoadedUserFormProps) {
  const t = useT();
  const load = useCallback(async (): Promise<Loaded> => {
    const [user, connections, folders, groups] = await Promise.all([
      userId === null ? null : api.user(userId),
      api.connections(),
      api.folders(),
      api.groups(),
    ]);
    const values = user
      ? {
          username: user.username,
          role: user.role,
          disabled: user.disabled,
          groups: user.groups,
          connections: user.connections,
          folders: user.folders,
        }
      : NEW_USER;
    return {
      values,
      choices: {connections, folders, groups},
      totpEnabled: user?.totpEnabled ?? false,
      hasPassword: user?.hasPassword ?? false,
    };
  }, [userId]);
  const data = useApiData(load);
  const title = userId === null ? t('users.drawer.newTitle') : t('users.drawer.editTitle');

  if (data.status !== 'ready') {
    return (
      <FormDrawerLayout title={title} onClose={onClose}>
        <AsyncContent data={data} errorTitle={t('users.drawer.loadError')}>
          {() => null}
        </AsyncContent>
      </FormDrawerLayout>
    );
  }
  return (
    <UserFormView
      userId={userId}
      title={title}
      initial={data.data.values}
      choices={data.data.choices}
      isSelf={isSelf}
      totpEnabled={data.data.totpEnabled}
      hasPassword={data.data.hasPassword}
      onClose={onClose}
      onSaved={onSaved}
      onTwoStepChange={onTwoStepChange}
    />
  );
}
