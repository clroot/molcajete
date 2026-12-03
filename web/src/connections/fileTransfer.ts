// File transfer parameters: guacd's SFTP (SSH) and drive (RDP) settings,
// and molcajeted's size limit.
import {translate, type TranslateFn} from '../i18n';
import type {ParameterField} from './protocols';

const SWITCHES: Record<string, string> = {
  ssh: 'enable-sftp',
  rdp: 'enable-drive',
};

/** The file transfer fields of a protocol (none for those without). */
export function fileTransferFields(protocol: string, t: TranslateFn = translate): ParameterField[] {
  const maxFileSize: ParameterField = {
    name: 'max-file-size',
    label: t('connections.fileTransfer.maxFileSize'),
    kind: 'number',
    description: t('connections.fileTransfer.maxFileSizeDescription'),
    placeholder: t('connections.fileTransfer.noLimit'),
  };

  if (protocol === 'ssh') {
    return [
      {
        name: 'enable-sftp',
        label: t('connections.fileTransfer.enableSftp'),
        kind: 'switch',
        description: t('connections.fileTransfer.enableSftpDescription'),
      },
      {
        name: 'sftp-root-directory',
        label: t('connections.fileTransfer.sftpRoot'),
        kind: 'text',
        description: t('connections.fileTransfer.sftpRootDescription'),
        placeholder: '/',
      },
      {
        name: 'sftp-disable-download',
        label: t('connections.fileTransfer.sftpDisableDownload'),
        kind: 'switch',
      },
      {name: 'sftp-disable-upload', label: t('connections.fileTransfer.sftpDisableUpload'), kind: 'switch'},
      maxFileSize,
    ];
  }
  if (protocol === 'rdp') {
    return [
      {
        name: 'enable-drive',
        label: t('connections.fileTransfer.enableDrive'),
        kind: 'switch',
        description: t('connections.fileTransfer.enableDriveDescription'),
      },
      {
        name: 'drive-path',
        label: t('connections.fileTransfer.drivePath'),
        kind: 'text',
        description: t('connections.fileTransfer.drivePathDescription'),
        placeholder: '/var/lib/molcajete/drives/finance-desktop',
      },
      {
        name: 'create-drive-path',
        label: t('connections.fileTransfer.createDrivePath'),
        kind: 'switch',
        description: t('connections.fileTransfer.createDrivePathDescription'),
      },
      {
        name: 'drive-name',
        label: t('connections.fileTransfer.driveName'),
        kind: 'text',
        placeholder: 'molcajete',
      },
      {name: 'disable-download', label: t('connections.fileTransfer.disableDownload'), kind: 'switch'},
      {name: 'disable-upload', label: t('connections.fileTransfer.disableUpload'), kind: 'switch'},
      maxFileSize,
    ];
  }
  return [];
}

/** The switch that turns file transfer on, if the protocol has one. */
export function fileTransferSwitch(protocol: string): string | null {
  return SWITCHES[protocol] ?? null;
}
