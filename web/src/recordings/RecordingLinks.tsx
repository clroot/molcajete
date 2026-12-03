import {VStack} from '@astryxdesign/core/Stack';
import {Link} from '@astryxdesign/core/Link';
import {Text} from '@astryxdesign/core/Text';
import {useT} from '../i18n';
import {href} from '../route';

/** Links to a session's recordings, oldest first; a dash when it has none. */
export default function RecordingLinks({ids}: {ids: string[]}) {
  const t = useT();
  if (ids.length === 0) return <Text color="secondary">{t('common.dash')}</Text>;
  if (ids.length === 1) return <Link href={href.playback(ids[0])}>{t('recordings.page.play')}</Link>;
  return (
    <VStack gap={0.5}>
      {ids.map((id, index) => (
        <Link key={id} href={href.playback(id)}>
          {t('recordings.page.playIndex', {index: index + 1})}
        </Link>
      ))}
    </VStack>
  );
}
