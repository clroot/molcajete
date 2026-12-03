import {useState} from 'react';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Button} from '@astryxdesign/core/Button';
import {Heading} from '@astryxdesign/core/Heading';
import {Text} from '@astryxdesign/core/Text';
import {StatusDot} from '@astryxdesign/core/StatusDot';
import {Timestamp} from '@astryxdesign/core/Timestamp';
import {useToast} from '@astryxdesign/core/Toast';
import {errorMessage} from '../api';
import {useT} from '../i18n';
import {formatParts} from '../i18n/formatParts';
import {canShowRecording} from './menuState';
import {sharingApi, type SessionRecording} from './sharing';

type Props = {
  pageId: string;
  recording: SessionRecording;
  onChange: () => void;
};

/** Starts and stops recording the session (session menu); nothing when it cannot be recorded. */
export default function RecordingSection({pageId, recording, onChange}: Props) {
  const t = useT();
  const showToast = useToast();
  const [isBusy, setIsBusy] = useState(false);
  // A recording that runs can be stopped even if the connection no longer allows starting one.
  const canStop = recording.active && !recording.always;
  if (!canShowRecording(recording)) return null;

  const run = async (action: () => Promise<unknown>, done: string) => {
    setIsBusy(true);
    try {
      await action();
      showToast({body: done});
      onChange();
    } catch (err) {
      showToast({body: errorMessage(err), type: 'error'});
    } finally {
      setIsBusy(false);
    }
  };

  return (
    <VStack gap={3}>
      <HStack gap={2} vAlign="center">
        <Heading level={3}>{t('session.recording.heading')}</Heading>
        {recording.active && <StatusDot variant="error" isPulsing label={t('session.badges.recording')} />}
      </HStack>
      {recording.always ? (
        <Text color="secondary">{t('session.recording.alwaysDescription')}</Text>
      ) : canStop ? (
        <>
          {recording.startedAt !== null && (
            <Text color="secondary">
              {formatParts(t('session.recording.sinceDescription'), {
                time: <Timestamp value={recording.startedAt} format="time" type="inherit" color="inherit" />,
              })}
            </Text>
          )}
          <Button
            label={t('session.recording.stop')}
            variant="destructive"
            isLoading={isBusy}
            onClick={() => run(() => sharingApi.stopRecording(pageId), t('session.recording.stoppedToast'))}
          />
        </>
      ) : (
        <>
          <Text color="secondary">{t('session.recording.onDemandDescription')}</Text>
          <Button
            label={t('session.recording.start')}
            isLoading={isBusy}
            onClick={() => run(() => sharingApi.startRecording(pageId), t('session.recording.startedToast'))}
          />
        </>
      )}
    </VStack>
  );
}
