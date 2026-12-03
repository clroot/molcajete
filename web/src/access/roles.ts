import type {Role} from '../api';
import {translate, type TranslateFn} from '../i18n';

export type RoleOption = {value: Role; label: string; description: string};

export function getRoles(t: TranslateFn = translate): RoleOption[] {
  return [
    {value: 'user', label: t('roles.user.label'), description: t('roles.user.description')},
    {
      value: 'connection_manager',
      label: t('roles.connectionManager.label'),
      description: t('roles.connectionManager.description'),
    },
    {value: 'admin', label: t('roles.admin.label'), description: t('roles.admin.description')},
  ];
}

export const ROLES: RoleOption[] = getRoles();

export const roleLabel = (role: Role, t: TranslateFn = translate) =>
  getRoles(t).find(r => r.value === role)?.label ?? role;
