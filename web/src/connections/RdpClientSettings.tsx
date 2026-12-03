import {VStack} from '@astryxdesign/core/Stack';
import {Selector} from '@astryxdesign/core/Selector';
import {Switch} from '@astryxdesign/core/Switch';
import {Heading} from '@astryxdesign/core/Heading';
import {useT} from '../i18n';
import type {RdpClientChoices} from './connectionForm';

type Props = {
  rdpClient: RdpClientChoices;
  /** Recorded sessions always use molcajete's client. */
  isRecorded: boolean;
  onChange: (rdpClient: RdpClientChoices) => void;
};

/** Which client RDP sessions open with, and whether the session menu switches between them. */
export default function RdpClientSettings({rdpClient, isRecorded, onChange}: Props) {
  const t = useT();
  const client = isRecorded ? 'molcajete' : rdpClient.client;
  const recordedMessage = t('connections.rdpClient.recordedDisabled');
  return (
    <VStack gap={4}>
      <Heading level={3}>{t('connections.rdpClient.heading')}</Heading>
      <Selector
        label={t('connections.rdpClient.openWith')}
        description={t('connections.rdpClient.openWithDescription')}
        value={client}
        onChange={value => {
          if (value) onChange({...rdpClient, client: value as RdpClientChoices['client']});
        }}
        options={[
          {value: 'molcajete', label: 'molcajete'},
          {value: 'ironrdp', label: 'IronRDP'},
        ]}
        isDisabled={isRecorded}
        disabledMessage={recordedMessage}
      />
      <Switch
        label={t('connections.rdpClient.allowSwitch')}
        description={t('connections.rdpClient.allowSwitchDescription')}
        value={!isRecorded && rdpClient.canSwitch}
        onChange={canSwitch => onChange({...rdpClient, canSwitch})}
        isDisabled={isRecorded}
        disabledMessage={recordedMessage}
      />
    </VStack>
  );
}
