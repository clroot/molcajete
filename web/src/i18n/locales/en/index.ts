import {enAdmin} from './admin';
import {enAuth} from './auth';
import {enCommon} from './common';
import {enConnections} from './connections';
import {enSession} from './session';

export const en = {
  ...enCommon,
  ...enAuth,
  ...enConnections,
  ...enAdmin,
  ...enSession,
} as const;

export type MessageKey = keyof typeof en;
