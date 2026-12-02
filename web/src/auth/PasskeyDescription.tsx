import {Text} from '@astryxdesign/core/Text';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import type {Passkey} from '../api';

/** Where a passkey works, and when it was added and last used. */
export default function PasskeyDescription({passkey}: {passkey: Passkey}) {
  return (
    <Text type="supporting" color="secondary">
      Works at {passkey.rpId} · Added <Timestamp value={passkey.createdAt} format="date" type="supporting" />
      {' · '}
      {passkey.lastUsedAt === null ? (
        'Never used'
      ) : (
        <>
          Last used <Timestamp value={passkey.lastUsedAt} format="auto" type="supporting" />
        </>
      )}
    </Text>
  );
}
