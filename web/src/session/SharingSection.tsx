import {useState} from 'react';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Grid} from '@astryxdesign/core/Grid';
import {List, ListItem} from '@astryxdesign/core/List';
import {Badge} from '@astryxdesign/core/Badge';
import {Selector} from '@astryxdesign/core/Selector';
import {Button} from '@astryxdesign/core/Button';
import {IconButton} from '@astryxdesign/core/IconButton';
import {Icon} from '@astryxdesign/core/Icon';
import {Heading} from '@astryxdesign/core/Heading';
import {Text} from '@astryxdesign/core/Text';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import {useToast} from '@astryxdesign/core/Toast';
import {ClipboardDocumentIcon, EyeIcon, TrashIcon, UserIcon} from '@heroicons/react/24/outline';
import {errorMessage} from '../api';
import {useT, type TranslateFn} from '../i18n';
import {formatParts} from '../i18n/formatParts';
import {shareUrl, sharingApi, type Participant, type SharedSession} from './sharing';

/** Choices for how long a new link lasts, in minutes. */
function getDurations(t: TranslateFn) {
  return [
    {value: 15, label: t('session.sharing.duration15m')},
    {value: 60, label: t('session.sharing.duration1h')},
    {value: 8 * 60, label: t('session.sharing.duration8h')},
    {value: 24 * 60, label: t('session.sharing.duration24h')},
  ];
}

function participantDescription(p: Participant, t: TranslateFn) {
  if (p.kind === 'shadow') return t('session.sharing.participantShadow');
  return p.readOnly ? t('session.sharing.participantWatching') : t('session.sharing.participantControl');
}

async function copy(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

type Props = {
  pageId: string;
  shared: SharedSession;
  onChange: () => void;
};

/** Who joined the session, and its share links (session menu). */
export default function SharingSection({pageId, shared, onChange}: Props) {
  const t = useT();
  const showToast = useToast();
  const [access, setAccess] = useState<'view' | 'control'>('view');
  const durations = getDurations(t).filter(d => d.value <= shared.maxLinkMinutes);
  const [minutes, setMinutes] = useState(() => durations.at(-1)?.value ?? shared.maxLinkMinutes);
  // Tokens are shown once: copying works for the links made in this page.
  const [tokens, setTokens] = useState<Record<string, string>>({});

  const copyLink = async (token: string) => {
    const copied = await copy(shareUrl(token));
    showToast(
      copied
        ? {body: t('session.sharing.copiedToast'), autoHideDuration: 4000}
        : {
            body: t('session.sharing.copyManualToast', {url: shareUrl(token)}),
            type: 'error',
            isAutoHide: false,
          },
    );
  };

  const create = async () => {
    try {
      const link = await sharingApi.createLink(pageId, access === 'view', minutes);
      if (link.token) {
        const token = link.token;
        setTokens(current => ({...current, [link.id]: token}));
        await copyLink(token);
      }
      onChange();
    } catch (err) {
      showToast({body: errorMessage(err), type: 'error'});
    }
  };

  const revoke = async (linkId: string) => {
    try {
      await sharingApi.revokeLink(pageId, linkId);
      showToast({body: t('session.sharing.revokedToast')});
      onChange();
    } catch (err) {
      showToast({body: errorMessage(err), type: 'error'});
    }
  };

  return (
    <VStack gap={4}>
      <Heading level={3}>{t('session.sharing.heading')}</Heading>
      {shared.participants.length === 0 ? (
        <Text color="secondary">{t('session.sharing.nobodyConnected')}</Text>
      ) : (
        <List
          density="compact"
          edge="flush"
          header={
            <HStack gap={2} vAlign="center">
              <Text weight="medium">{t('session.sharing.connectedList')}</Text>
              <Badge variant="neutral" label={String(shared.participants.length)} />
            </HStack>
          }
          hasDividers>
          {shared.participants.map(p => (
            <ListItem
              key={p.id}
              itemKey={p.id}
              startContent={<Icon icon={p.readOnly ? EyeIcon : UserIcon} color="secondary" />}
              label={p.username}
              description={participantDescription(p, t)}
            />
          ))}
        </List>
      )}
      {shared.sharing && (
        <VStack gap={3}>
          {shared.links.length > 0 && (
            <List
              density="compact"
              edge="flush"
              header={
                <HStack gap={2} vAlign="center">
                  <Text weight="medium">{t('session.sharing.linksList')}</Text>
                  <Badge variant="neutral" label={String(shared.links.length)} />
                </HStack>
              }
              hasDividers>
              {shared.links.map(link => {
                const token = tokens[link.id];
                return (
                  <ListItem
                    key={link.id}
                    itemKey={link.id}
                    label={link.readOnly ? t('session.sharing.viewOnly') : t('session.sharing.canControl')}
                    description={
                      <Text type="supporting" color="secondary">
                        {link.joined > 0
                          ? formatParts(t('session.sharing.untilWithJoined'), {
                              time: <Timestamp value={link.expiresAt} format="time" type="supporting" />,
                              joined: link.joined,
                            })
                          : formatParts(t('session.sharing.until'), {
                              time: <Timestamp value={link.expiresAt} format="time" type="supporting" />,
                            })}
                      </Text>
                    }
                    endContent={
                      <HStack gap={1}>
                        {token && (
                          <IconButton
                            label={t('session.sharing.copyLink')}
                            tooltip={t('session.sharing.copyLink')}
                            icon={<Icon icon={ClipboardDocumentIcon} />}
                            variant="ghost"
                            size="sm"
                            onClick={() => copyLink(token)}
                          />
                        )}
                        <IconButton
                          label={t('session.sharing.revokeLink')}
                          tooltip={t('session.sharing.revokeLink')}
                          icon={<Icon icon={TrashIcon} />}
                          variant="ghost"
                          size="sm"
                          clickAction={() => revoke(link.id)}
                        />
                      </HStack>
                    }
                  />
                );
              })}
            </List>
          )}
          <Grid columns={2} gap={3}>
            <Selector
              label={t('session.sharing.peopleWithLink')}
              value={access}
              onChange={value => setAccess(value === 'control' ? 'control' : 'view')}
              options={[
                {value: 'view', label: t('session.sharing.canWatch')},
                {value: 'control', label: t('session.sharing.canWatchAndControl')},
              ]}
            />
            <Selector
              label={t('session.sharing.expiresAfter')}
              value={String(minutes)}
              onChange={value => value && setMinutes(Number(value))}
              options={(durations.length > 0
                ? durations
                : [{value: minutes, label: t('session.sharing.durationMinutes', {minutes})}]
              ).map(d => ({value: String(d.value), label: d.label}))}
            />
          </Grid>
          <Text type="supporting" color="secondary">
            {t('session.sharing.expiresDescription')}
          </Text>
          <Button label={t('session.sharing.createAndCopy')} variant="secondary" clickAction={create} />
        </VStack>
      )}
    </VStack>
  );
}
