import {Text} from '@astryxdesign/core/Text';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import type {Passkey} from '../api';
import {useT} from '../i18n';
import {formatParts} from '../i18n/formatParts';

/** Where a passkey works, and when it was added and last used. */
export default function PasskeyDescription({passkey}: {passkey: Passkey}) {
  const t = useT();
  return (
    <Text type="supporting" color="secondary">
      {passkey.lastUsedAt === null
        ? formatParts(t('auth.passkey.descriptionNever'), {
            rpId: passkey.rpId,
            added: <Timestamp value={passkey.createdAt} format="date" type="supporting" />,
          })
        : formatParts(t('auth.passkey.descriptionUsed'), {
            rpId: passkey.rpId,
            added: <Timestamp value={passkey.createdAt} format="date" type="supporting" />,
            lastUsed: <Timestamp value={passkey.lastUsedAt} format="auto" type="supporting" />,
          })}
    </Text>
  );
}
