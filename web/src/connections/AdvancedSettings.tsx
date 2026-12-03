import {VStack, HStack} from '@astryxdesign/core/Stack';
import {TextInput} from '@astryxdesign/core/TextInput';
import {Button} from '@astryxdesign/core/Button';
import {IconButton} from '@astryxdesign/core/IconButton';
import {Collapsible} from '@astryxdesign/core/Collapsible';
import {Heading} from '@astryxdesign/core/Heading';
import {Text} from '@astryxdesign/core/Text';
import {PlusIcon, TrashIcon} from '@heroicons/react/24/outline';
import {useT} from '../i18n';
import {
  extraParameter,
  isGuacdPortValid,
  isHandshakeTimeoutValid,
  otherStoredSecrets,
  type ConnectionForm,
  type ExtraParameter,
} from './connectionForm';
import ParameterInput, {type StoredSecret} from './ParameterInput';
import {isSensitive} from './secrets';

type Props = {
  form: ConnectionForm;
  onChange: (patch: Partial<ConnectionForm>) => void;
  storedSecret: (name: string) => StoredSecret | undefined;
};

/** guacd override and free parameters, collapsed unless already in use. */
export default function AdvancedSettings({form, onChange, storedSecret}: Props) {
  const t = useT();
  const otherSecrets = otherStoredSecrets(form);
  const isInUse =
    form.extras.length > 0 ||
    form.guacdHost !== '' ||
    otherSecrets.length > 0 ||
    form.guacdHandshakeTimeout !== '';
  return (
    <Collapsible
      defaultIsOpen={isInUse}
      trigger={<Heading level={3}>{t('connections.advanced.heading')}</Heading>}>
      <VStack gap={5} paddingBlockStart={3}>
        <VStack gap={4}>
          <Text color="secondary">{t('connections.advanced.description')}</Text>
          <TextInput
            label={t('connections.advanced.guacdHost')}
            value={form.guacdHost}
            onChange={guacdHost => onChange({guacdHost})}
            placeholder={t('connections.param.defaultPlaceholder')}
          />
          <TextInput
            label={t('connections.advanced.guacdPort')}
            value={form.guacdPort}
            onChange={guacdPort => onChange({guacdPort})}
            placeholder={t('connections.advanced.sameAsGateway')}
            inputMode="numeric"
            isDisabled={!form.guacdHost.trim()}
            status={
              isGuacdPortValid(form)
                ? undefined
                : {type: 'error', message: t('connections.advanced.invalidPort')}
            }
          />
          <TextInput
            label={t('connections.advanced.timeout')}
            description={t('connections.advanced.timeoutDescription')}
            value={form.guacdHandshakeTimeout}
            onChange={guacdHandshakeTimeout => onChange({guacdHandshakeTimeout})}
            placeholder={t('connections.advanced.sameAsGateway')}
            inputMode="numeric"
            status={
              isHandshakeTimeoutValid(form)
                ? undefined
                : {type: 'error', message: t('connections.advanced.invalidTimeout')}
            }
          />
        </VStack>
        {otherSecrets.length > 0 && (
          <VStack gap={4}>
            {otherSecrets.map(name => (
              <ParameterInput
                key={name}
                field={{name, label: name, kind: 'password'}}
                value={form.fields[name] ?? ''}
                onChange={value => onChange({fields: {...form.fields, [name]: value}})}
                secret={storedSecret(name)}
              />
            ))}
          </VStack>
        )}
        <ExtraParameters extras={form.extras} onChange={extras => onChange({extras})} />
      </VStack>
    </Collapsible>
  );
}

type ExtraParametersProps = {
  extras: ExtraParameter[];
  onChange: (extras: ExtraParameter[]) => void;
};

function ExtraParameters({extras, onChange}: ExtraParametersProps) {
  const t = useT();
  const replace = (key: number, patch: Partial<ExtraParameter>) =>
    onChange(extras.map(e => (e.key === key ? {...e, ...patch} : e)));

  return (
    <VStack gap={3}>
      <VStack gap={1}>
        <Text weight="semibold">{t('connections.advanced.otherParameters')}</Text>
        <Text color="secondary">{t('connections.advanced.otherParametersDescription')}</Text>
      </VStack>
      {extras.map(row => (
        <HStack key={row.key} gap={2} vAlign="end">
          <TextInput
            label={t('connections.advanced.parameter')}
            value={row.name}
            onChange={name => replace(row.key, {name})}
            autoCapitalize="none"
            hasSpellCheck={false}
            width="100%"
          />
          <TextInput
            label={t('connections.advanced.value')}
            value={row.value}
            onChange={value => replace(row.key, {value})}
            type={isSensitive(row.name) ? 'password' : 'text'}
            autoComplete={isSensitive(row.name) ? 'new-password' : 'off'}
            hasSpellCheck={false}
            width="100%"
          />
          <IconButton
            label={t('connections.advanced.removeParameter', {
              name: row.name || t('connections.advanced.unnamedParameter'),
            })}
            icon={<TrashIcon width={16} height={16} />}
            variant="ghost"
            onClick={() => onChange(extras.filter(e => e.key !== row.key))}
          />
        </HStack>
      ))}
      <HStack>
        <Button
          label={t('connections.advanced.addParameter')}
          size="sm"
          icon={<PlusIcon width={16} height={16} />}
          onClick={() => onChange([...extras, extraParameter()])}
        />
      </HStack>
    </VStack>
  );
}
