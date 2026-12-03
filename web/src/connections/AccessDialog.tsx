import {useCallback, useState} from 'react';
import {MultiSelector} from '@astryxdesign/core/MultiSelector';
import {Text} from '@astryxdesign/core/Text';
import {api, type Access, type Group, type User} from '../api';
import {useT} from '../i18n';
import {useApiData} from '../useApiData';
import AsyncContent from '../shell/AsyncContent';
import FormDialog from '../shell/FormDialog';

/** A connection or folder whose grants to edit. */
export type AccessTarget = {kind: 'connection' | 'folder'; id: string; name: string};

type Loaded = {access: Access; users: User[]; groups: Group[]};

type Props = {
  target: AccessTarget;
  onClose: () => void;
  onSaved: (target: AccessTarget) => void;
};

/** Who may open a connection, or everything in a folder. Mount it while open. */
export default function AccessDialog({target, onClose, onSaved}: Props) {
  const t = useT();
  const load = useCallback(async (): Promise<Loaded> => {
    const [access, users, groups] = await Promise.all([
      target.kind === 'connection' ? api.connectionAccess(target.id) : api.folderAccess(target.id),
      api.users(),
      api.groups(),
    ]);
    return {access, users, groups};
  }, [target]);
  const data = useApiData(load);
  const [edited, setEdited] = useState<Access | null>(null);
  const access = edited ?? (data.status === 'ready' ? data.data.access : null);

  const save = async () => {
    if (access === null) return;
    if (target.kind === 'connection') await api.setConnectionAccess(target.id, access);
    else await api.setFolderAccess(target.id, access);
    onSaved(target);
  };

  return (
    <FormDialog
      isOpen
      title={t('connections.accessDialog.title', {name: target.name})}
      subtitle={
        target.kind === 'folder'
          ? t('connections.accessDialog.folderSubtitle')
          : t('connections.accessDialog.connectionSubtitle')
      }
      submitLabel={t('common.save')}
      onClose={onClose}
      onSubmit={save}>
      <AsyncContent data={data} errorTitle={t('connections.accessDialog.loadError')}>
        {({users, groups}) =>
          access && (
            <>
              <MultiSelector
                label={t('connections.accessDialog.users')}
                value={access.users}
                onChange={ids => setEdited({...access, users: ids})}
                options={users.map(u => ({value: u.id, label: u.username}))}
                triggerDisplay="badges"
                placeholder={t('connections.accessDialog.noUsers')}
                hasSearch
                searchPlaceholder={t('connections.accessDialog.searchUsers')}
              />
              <MultiSelector
                label={t('connections.accessDialog.groups')}
                value={access.groups}
                onChange={ids => setEdited({...access, groups: ids})}
                options={groups.map(g => ({value: g.id, label: g.name}))}
                triggerDisplay="badges"
                placeholder={t('connections.accessDialog.noGroups')}
                hasSearch
                searchPlaceholder={t('connections.accessDialog.searchGroups')}
                emptyText={t('users.form.noGroupsYet')}
              />
              <Text type="supporting" color="secondary">
                {t('roles.managersAndAdminsAll')}
              </Text>
            </>
          )
        }
      </AsyncContent>
    </FormDialog>
  );
}
