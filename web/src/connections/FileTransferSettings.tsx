import {VStack} from '@astryxdesign/core/Stack';
import {Heading} from '@astryxdesign/core/Heading';
import {useT} from '../i18n';
import ParameterInput from './ParameterInput';
import {fileTransferFields, fileTransferSwitch} from './fileTransfer';

type Props = {
  protocol: string;
  fields: Record<string, string>;
  onChange: (name: string, value: string) => void;
};

/** The *File transfer* section, for protocols that have one. */
export default function FileTransferSettings({protocol, fields, onChange}: Props) {
  const t = useT();
  const enable = fileTransferSwitch(protocol);
  if (!enable) return null;
  const [toggle, ...details] = fileTransferFields(protocol, t);
  const isOn = fields[enable] === 'true';
  return (
    <VStack gap={4}>
      <Heading level={3}>{t('connections.fileTransfer.heading')}</Heading>
      <ParameterInput
        field={toggle}
        value={fields[toggle.name] ?? ''}
        onChange={value => onChange(toggle.name, value)}
      />
      {isOn &&
        details.map(field => (
          <ParameterInput
            key={field.name}
            field={field}
            value={fields[field.name] ?? ''}
            onChange={value => onChange(field.name, value)}
          />
        ))}
    </VStack>
  );
}
