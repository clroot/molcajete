// Text for how sessions ended.
import {translate, type MessageKey, type TranslateFn} from '../i18n';
import type {EndReason, HistoryEntry} from './api';

export type Outcome = {label: string; variant: 'success' | 'warning' | 'error'};

const REASON_KEYS: Record<EndReason, MessageKey> = {
  admin: 'activity.outcome.reason.admin',
  user_disabled: 'activity.outcome.reason.user_disabled',
  user_deleted: 'activity.outcome.reason.user_deleted',
  access_revoked: 'activity.outcome.reason.access_revoked',
  owner_left: 'activity.outcome.reason.owner_left',
  link_revoked: 'activity.outcome.reason.link_revoked',
};

/** Guacamole statuses a session commonly closes with. */
const STATUS_KEYS: Record<number, MessageKey> = {
  0x0200: 'activity.outcome.status.0x0200',
  0x0202: 'activity.outcome.status.0x0202',
  0x0203: 'activity.outcome.status.0x0203',
  0x0207: 'activity.outcome.status.0x0207',
  0x0208: 'activity.outcome.status.0x0208',
  0x0209: 'activity.outcome.status.0x0209',
  0x020a: 'activity.outcome.status.0x020a',
  0x020b: 'activity.outcome.status.0x020b',
  0x0300: 'activity.outcome.status.0x0300',
  0x0301: 'activity.outcome.status.0x0301',
  0x0303: 'activity.outcome.status.0x0303',
  0x0308: 'activity.outcome.status.0x0308',
};

/** How a session ended, for the history. */
export function outcome(
  entry: Pick<HistoryEntry, 'endStatus' | 'endReason'>,
  t: TranslateFn = translate,
): Outcome {
  if (entry.endReason) {
    const key = REASON_KEYS[entry.endReason];
    return {label: key ? t(key) : entry.endReason, variant: 'warning'};
  }
  if (entry.endStatus < 0x0100) return {label: t('activity.outcome.closed'), variant: 'success'};
  const statusKey = STATUS_KEYS[entry.endStatus];
  const name = statusKey ? t(statusKey) : t('activity.outcome.error');
  return {label: t('activity.outcome.statusFormat', {name, code: entry.endStatus}), variant: 'error'};
}
