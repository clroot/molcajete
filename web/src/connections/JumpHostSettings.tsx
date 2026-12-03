import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Collapsible} from '@astryxdesign/core/Collapsible';
import {Heading} from '@astryxdesign/core/Heading';
import {Text} from '@astryxdesign/core/Text';
import {Badge} from '@astryxdesign/core/Badge';
import {useT} from '../i18n';
import ParameterInput, {type StoredSecret} from './ParameterInput';
import {countJumpHops} from './connectionForm';
import {getJumpHostFields} from './jumpHosts';

type Props = {
  fields: Record<string, string>;
  onChange: (name: string, value: string) => void;
  storedSecret: (name: string) => StoredSecret | undefined;
};

/** The *SSH jump hosts* section, collapsed unless a jump host is set. */
export default function JumpHostSettings({fields, onChange, storedSecret}: Props) {
  const t = useT();
  const hopCount = countJumpHops(fields['jump-hosts']);
  return (
    <Collapsible
      defaultIsOpen={hopCount > 0}
      trigger={
        <HStack gap={2} vAlign="center">
          <Heading level={3}>{t('connections.jumpHosts.heading')}</Heading>
          {hopCount > 0 && <Badge variant="neutral" label={String(hopCount)} />}
        </HStack>
      }>
      <VStack gap={4} paddingBlockStart={3}>
        <Text color="secondary">{t('connections.jumpHosts.description')}</Text>
        {getJumpHostFields(t).map(field => (
          <ParameterInput
            key={field.name}
            field={field}
            value={fields[field.name] ?? ''}
            onChange={value => onChange(field.name, value)}
            secret={storedSecret(field.name)}
          />
        ))}
      </VStack>
    </Collapsible>
  );
}
