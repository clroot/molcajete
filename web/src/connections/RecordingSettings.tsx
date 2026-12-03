import {VStack} from '@astryxdesign/core/Stack';
import {Switch} from '@astryxdesign/core/Switch';
import {Banner} from '@astryxdesign/core/Banner';
import {Heading} from '@astryxdesign/core/Heading';
import {api} from '../api';
import {useT} from '../i18n';
import {useApiData} from '../useApiData';
import type {RecordingChoices} from './connectionForm';

type Props = {
  recording: RecordingChoices;
  onChange: (recording: RecordingChoices) => void;
};

/** *Record sessions*, recording from the session menu, and what a recording holds. */
export default function RecordingSettings({recording, onChange}: Props) {
  const t = useT();
  const settings = useApiData(api.settings);
  const isOffInGateway = settings.status === 'ready' && !settings.data.recordings;
  const update = (patch: Partial<RecordingChoices>) => onChange({...recording, ...patch});

  return (
    <VStack gap={4}>
      <Heading level={3}>{t('connections.recording.heading')}</Heading>
      <Switch
        label={t('connections.recording.record')}
        description={t('connections.recording.recordDescription')}
        value={recording.record}
        onChange={record => update({record})}
      />
      {!recording.record && (
        <Switch
          label={t('connections.recording.onDemand')}
          description={t('connections.recording.onDemandDescription')}
          value={recording.onDemand}
          onChange={onDemand => update({onDemand})}
        />
      )}
      {(recording.record || recording.onDemand) && isOffInGateway && (
        <Banner
          status="warning"
          title={t('connections.recording.offInGatewayTitle')}
          description={t('connections.recording.offInGatewayDescription')}
        />
      )}
      {(recording.record || recording.onDemand) && (
        <VStack gap={4}>
          <Switch
            label={t('connections.recording.mouse')}
            description={t('connections.recording.mouseDescription')}
            value={recording.mouse}
            onChange={mouse => update({mouse})}
          />
          <Switch
            label={t('connections.recording.keys')}
            description={t('connections.recording.keysDescription')}
            value={recording.keys}
            onChange={keys => update({keys})}
          />
          {recording.keys && (
            <Banner
              status="warning"
              title={t('connections.recording.keysWarningTitle')}
              description={
                recording.record
                  ? t('connections.recording.keysWarningAllAdmins')
                  : t('connections.recording.keysWarningWithUser')
              }
            />
          )}
          <Switch
            label={t('connections.recording.molcajeteFormats')}
            description={t('connections.recording.molcajeteFormatsDescription')}
            value={recording.molcajeteFormats}
            onChange={molcajeteFormats => update({molcajeteFormats})}
          />
        </VStack>
      )}
    </VStack>
  );
}
