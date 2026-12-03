import {useState} from 'react';
import {TextInput} from '@astryxdesign/core/TextInput';
import {api, type Folder} from '../api';
import {useT} from '../i18n';
import FormDialog from '../shell/FormDialog';

/** Creates a folder inside `parentId`, or renames `folder`. */
export type FolderDialogState =
  {mode: 'create'; parentId: string | null; parentName?: string} | {mode: 'rename'; folder: Folder};

type Props = {
  state: FolderDialogState;
  onClose: () => void;
  onSaved: (folder: Folder) => void;
};

/** Mount it with a `key` per folder, while open. */
export default function FolderDialog({state, onClose, onSaved}: Props) {
  const t = useT();
  const [name, setName] = useState(state.mode === 'rename' ? state.folder.name : '');

  const save = async () => {
    if (!name.trim()) throw new Error(t('connections.folderDialog.missingName'));
    const saved =
      state.mode === 'create'
        ? await api.createFolder(name.trim(), state.parentId)
        : await api.renameFolder(state.folder.id, name.trim());
    onSaved(saved);
  };

  const isNew = state.mode === 'create';
  return (
    <FormDialog
      isOpen
      title={isNew ? t('connections.folderDialog.newTitle') : t('connections.folderDialog.renameTitle')}
      subtitle={
        state.mode === 'create' && state.parentName
          ? t('connections.folderDialog.inParent', {parent: state.parentName})
          : undefined
      }
      submitLabel={isNew ? t('connections.folderDialog.createSubmit') : t('common.save')}
      onClose={onClose}
      onSubmit={save}>
      <TextInput label={t('common.name')} value={name} onChange={setName} isRequired hasAutoFocus />
    </FormDialog>
  );
}
