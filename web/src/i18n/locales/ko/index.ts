import type {MessageKey} from '../en';
import {koAdmin} from './admin';
import {koAuth} from './auth';
import {koCommon} from './common';
import {koConnections} from './connections';
import {koSession} from './session';

export const ko = {
  ...koCommon,
  ...koAuth,
  ...koConnections,
  ...koAdmin,
  ...koSession,
} as const satisfies Record<MessageKey, string>;
