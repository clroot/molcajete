import {useCallback} from 'react';
import {api, type Connection, type Folder, type PluginProtocol} from '../api';
import {useT} from '../i18n';
import {FormDrawer, FormDrawerLayout} from '../shell/FormDrawer';
import AsyncContent from '../shell/AsyncContent';
import type {DrawerState} from '../shell/drawerState';
import {useApiData} from '../useApiData';
import {emptyConnectionForm, toConnectionForm} from './connectionForm';
import ConnectionFormView from './ConnectionFormView';

type Props = {
  state: DrawerState;
  folders: Folder[];
  plugins: readonly PluginProtocol[];
  /** Where a new connection goes by default; null for the top level. */
  newConnectionFolder: string | null;
  onClose: () => void;
  onSaved: (connection: Connection) => void;
};

/** Creates a connection, or edits one once it has loaded. */
export default function ConnectionDrawer({
  state,
  folders,
  plugins,
  newConnectionFolder,
  onClose,
  onSaved,
}: Props) {
  const t = useT();
  return (
    <FormDrawer
      isOpen={state.mode !== 'closed'}
      title={t('connections.drawer.label')}
      width={560}
      onClose={onClose}>
      {state.mode === 'create' && (
        <ConnectionFormView
          isNew
          initial={emptyConnectionForm(newConnectionFolder)}
          folders={folders}
          plugins={plugins}
          onClose={onClose}
          onSaved={onSaved}
        />
      )}
      {state.mode === 'edit' && (
        <EditConnection
          key={state.id}
          id={state.id}
          folders={folders}
          plugins={plugins}
          onClose={onClose}
          onSaved={onSaved}
        />
      )}
    </FormDrawer>
  );
}

type EditProps = {
  id: string;
  folders: Folder[];
  plugins: readonly PluginProtocol[];
  onClose: () => void;
  onSaved: (connection: Connection) => void;
};

function EditConnection({id, folders, plugins, onClose, onSaved}: EditProps) {
  const t = useT();
  const fetchConnection = useCallback(() => api.connection(id), [id]);
  const connection = useApiData(fetchConnection);

  // The form mounts only with the loaded values, so nothing typed into it
  // can be replaced by a late response.
  if (connection.status !== 'ready') {
    return (
      <FormDrawerLayout title={t('connections.drawer.editTitle')} subtitle={id} onClose={onClose}>
        <AsyncContent data={connection} errorTitle={t('connections.drawer.loadError')}>
          {() => null}
        </AsyncContent>
      </FormDrawerLayout>
    );
  }
  return (
    <ConnectionFormView
      isNew={false}
      initial={toConnectionForm(connection.data, plugins)}
      folders={folders}
      plugins={plugins}
      onClose={onClose}
      onSaved={onSaved}
    />
  );
}
