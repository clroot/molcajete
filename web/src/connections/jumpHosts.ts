// SSH jump hosts: molcajeted parameters every protocol takes (guacd
// ignores them). Per-hop values (jump-host-2-password, ...) are edited as
// other parameters under Advanced.
import {translate, type TranslateFn} from '../i18n';
import type {ParameterField} from './protocols';

export function getJumpHostFields(t: TranslateFn = translate): ParameterField[] {
  return [
    {
      name: 'jump-hosts',
      label: t('connections.jumpHosts.hosts'),
      kind: 'multiline',
      description: t('connections.jumpHosts.hostsDescription'),
      placeholder: 'admin@bastion.example.com:22',
    },
    {
      name: 'jump-host-username',
      label: t('common.username'),
      kind: 'text',
      description: t('connections.jumpHosts.usernameDescription'),
    },
    {name: 'jump-host-password', label: t('common.password'), kind: 'password'},
    {
      name: 'jump-host-private-key',
      label: t('connections.jumpHosts.privateKey'),
      kind: 'multiline',
      placeholder: '-----BEGIN OPENSSH PRIVATE KEY-----',
    },
    {name: 'jump-host-passphrase', label: t('connections.jumpHosts.passphrase'), kind: 'password'},
    {
      name: 'jump-host-host-key',
      label: t('connections.jumpHosts.hostKey'),
      kind: 'multiline',
      description: t('connections.jumpHosts.hostKeyDescription'),
      placeholder: 'ssh-ed25519 AAAA…',
    },
  ];
}

export const JUMP_HOST_FIELDS: ParameterField[] = getJumpHostFields();

export const JUMP_HOST_PARAMETERS = new Set(JUMP_HOST_FIELDS.map(f => f.name));

/** A readable label for a parameter the daemon asks for (`required`). */
export function requiredLabel(parameter: string, t: TranslateFn = translate): string {
  if (parameter === 'jump-host-username') return t('connections.jumpHosts.requiredUsername');
  if (parameter === 'jump-host-password') return t('connections.jumpHosts.requiredPassword');
  const hop = /^jump-host-(\d+)-password$/.exec(parameter);
  if (hop) return t('connections.jumpHosts.requiredHopPassword', {hop: hop[1]});
  return parameter;
}
