import {useEffect, useRef, useState} from 'react';
import {Banner} from '@astryxdesign/core/Banner';
import {Button} from '@astryxdesign/core/Button';
import {Card} from '@astryxdesign/core/Card';
import {Dialog, DialogHeader} from '@astryxdesign/core/Dialog';
import {Layout, LayoutContent, LayoutFooter} from '@astryxdesign/core/Layout';
import {Spinner} from '@astryxdesign/core/Spinner';
import {HStack, VStack} from '@astryxdesign/core/Stack';
import {Text} from '@astryxdesign/core/Text';
import {
  api,
  errorMessage,
  type PluginActionResult,
  type PluginFieldOption,
  type PluginSetupAction,
} from '../api';
import {useLocale, useT} from '../i18n';
import {localizedText} from './protocols';

type Props = {
  pluginId: string;
  protocol: string;
  connectionId?: string;
  actions: readonly PluginSetupAction[];
  parameters: Record<string, string>;
  onApplyParameters: (params: Record<string, string>) => void;
  onApplyFieldOptions: (options: Record<string, PluginFieldOption[]>) => void;
};

type PendingState = {
  action: PluginSetupAction;
  result: PluginActionResult;
};

const DEFAULT_POLL_MS = 1500;

/** Renders plugin-declared setup actions (e.g. PIN pairing or app discovery). */
export default function PluginSetupActions({
  pluginId,
  protocol,
  connectionId,
  actions,
  parameters,
  onApplyParameters,
  onApplyFieldOptions,
}: Props) {
  const {locale, t} = useI18nState();
  const [runningId, setRunningId] = useState<string | null>(null);
  const [pending, setPending] = useState<PendingState | null>(null);
  const [notice, setNotice] = useState<{
    kind: 'success' | 'error';
    text: string;
    description?: string;
  } | null>(null);
  const cancelledRef = useRef(false);
  const timerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(() => {
    return () => {
      cancelledRef.current = true;
      clearTimeout(timerRef.current);
    };
  }, []);

  const stopPending = () => {
    cancelledRef.current = true;
    clearTimeout(timerRef.current);
    setPending(null);
    setRunningId(null);
  };

  const handleResult = (action: PluginSetupAction, result: PluginActionResult) => {
    if (cancelledRef.current) return;
    if (result.status === 'pending') {
      setPending({action, result});
      const delay = Math.max(250, result.pollIntervalMs ?? DEFAULT_POLL_MS);
      timerRef.current = setTimeout(() => {
        if (cancelledRef.current) return;
        api
          .runPluginAction(pluginId, action.id, {
            connectionId,
            protocol,
            parameters,
            continuation: result.continuation,
          })
          .then(
            next => handleResult(action, next),
            err => {
              if (cancelledRef.current) return;
              setPending(null);
              setRunningId(null);
              setNotice({kind: 'error', text: errorMessage(err)});
            },
          );
      }, delay);
      return;
    }

    setPending(null);
    setRunningId(null);
    if (result.status === 'failed') {
      setNotice({kind: 'error', text: result.message || t('connections.pluginActions.failed')});
      return;
    }
    const hasSetParameters =
      result.setParameters !== undefined && Object.keys(result.setParameters).length > 0;
    if (hasSetParameters && result.setParameters) {
      onApplyParameters(result.setParameters);
    }
    if (result.fieldOptions && Object.keys(result.fieldOptions).length > 0) {
      onApplyFieldOptions(result.fieldOptions);
    }
    setNotice({
      kind: 'success',
      text: result.message || t('connections.pluginActions.completed'),
      description: hasSetParameters ? t('connections.pluginActions.saveToKeep') : undefined,
    });
  };

  const trigger = async (action: PluginSetupAction) => {
    cancelledRef.current = false;
    clearTimeout(timerRef.current);
    setNotice(null);
    setRunningId(action.id);
    try {
      const result = await api.runPluginAction(pluginId, action.id, {
        connectionId,
        protocol,
        parameters,
      });
      handleResult(action, result);
    } catch (err) {
      if (!cancelledRef.current) {
        setRunningId(null);
        setNotice({kind: 'error', text: errorMessage(err)});
      }
    }
  };

  return (
    <VStack gap={3}>
      <HStack gap={2} wrap="wrap">
        {actions.map(action => (
          <Button
            key={action.id}
            label={localizedText(action.label, action.labels, locale)}
            variant="secondary"
            size="sm"
            isLoading={runningId === action.id}
            isDisabled={runningId !== null && runningId !== action.id}
            onClick={() => trigger(action)}
          />
        ))}
      </HStack>
      {actions.map(action => {
        const description = action.description
          ? localizedText(action.description, action.descriptions, locale)
          : action.descriptions
            ? localizedText('', action.descriptions, locale)
            : '';
        return description ? (
          <Text key={`${action.id}-desc`} type="supporting" color="secondary">
            {description}
          </Text>
        ) : null;
      })}
      {notice && <Banner status={notice.kind} title={notice.text} description={notice.description} />}
      <Dialog
        isOpen={pending !== null}
        onOpenChange={open => {
          if (!open) stopPending();
        }}
        purpose="info"
        width={420}>
        {pending && (
          <Layout
            header={
              <DialogHeader
                title={localizedText(pending.action.label, pending.action.labels, locale)}
                onOpenChange={open => {
                  if (!open) stopPending();
                }}
              />
            }
            content={
              <LayoutContent>
                <VStack gap={4} hAlign="center">
                  <Spinner size="lg" />
                  <Text justify="center">
                    {pending.result.message || t('connections.pluginActions.waiting')}
                  </Text>
                  {pending.result.code && (
                    <Card padding={4}>
                      <Text type="code" size="2xl" weight="bold" hasTabularNumbers justify="center">
                        {pending.result.code}
                      </Text>
                    </Card>
                  )}
                </VStack>
              </LayoutContent>
            }
            footer={
              <LayoutFooter>
                <HStack hAlign="end">
                  <Button label={t('common.cancel')} variant="secondary" onClick={stopPending} />
                </HStack>
              </LayoutFooter>
            }
          />
        )}
      </Dialog>
    </VStack>
  );
}

function useI18nState() {
  const locale = useLocale();
  const t = useT();
  return {locale, t};
}
