import {VStack, HStack, StackItem} from '@astryxdesign/core/Stack';
import {TextInput} from '@astryxdesign/core/TextInput';
import {Button} from '@astryxdesign/core/Button';
import {IconButton} from '@astryxdesign/core/IconButton';
import {Divider} from '@astryxdesign/core/Divider';
import {Heading} from '@astryxdesign/core/Heading';
import {Text} from '@astryxdesign/core/Text';
import {PlusIcon, TrashIcon} from '@heroicons/react/24/outline';
import type {PluginProtocol} from '../api';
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
  isPlugin?: boolean;
  plugins?: readonly PluginProtocol[];
};

/** guacd override and free parameters. */
export default function AdvancedSettings({
  form,
  onChange,
  storedSecret,
  isPlugin = false,
  plugins = [],
}: Props) {
  const t = useT();
  const otherSecrets = otherStoredSecrets(form, plugins);
  return (
    <VStack gap={5}>
      {!isPlugin && (
        <VStack gap={4}>
          <Heading level={3}>{t('connections.advanced.daemonHeading')}</Heading>
          <Text color="secondary">{t('connections.advanced.description')}</Text>
          <HStack gap={3} vAlign="start">
            <StackItem size="fill">
              <TextInput
                label={t('connections.advanced.guacdHost')}
                value={form.guacdHost}
                onChange={guacdHost => onChange({guacdHost})}
                placeholder={t('connections.param.defaultPlaceholder')}
                width="100%"
              />
            </StackItem>
            <TextInput
              label={t('connections.advanced.guacdPort')}
              value={form.guacdPort}
              onChange={guacdPort => onChange({guacdPort})}
              placeholder={t('connections.param.defaultPlaceholder')}
              inputMode="numeric"
              isDisabled={!form.guacdHost.trim()}
              width={128}
              status={
                isGuacdPortValid(form)
                  ? undefined
                  : {type: 'error', message: t('connections.advanced.invalidPort')}
              }
            />
          </HStack>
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
      )}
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
      {(!isPlugin || otherSecrets.length > 0) && <Divider />}
      <ExtraParameters extras={form.extras} onChange={extras => onChange({extras})} />
    </VStack>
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
