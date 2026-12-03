import {Badge} from '@astryxdesign/core/Badge';
import {Text} from '@astryxdesign/core/Text';
import type {Role} from '../api';
import {useT} from '../i18n';
import {roleLabel} from './roles';

/** A role as the Users and Groups tables show it. */
export default function RoleBadge({role}: {role: Role}) {
  const t = useT();
  const label = roleLabel(role, t);
  if (role === 'user') return <Text>{label}</Text>;
  return <Badge variant={role === 'admin' ? 'info' : 'neutral'} label={label} />;
}
