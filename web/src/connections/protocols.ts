// Connection form fields per guacd protocol. Parameters not listed here
// are edited as free key/value pairs.
import {translate, type TranslateFn} from '../i18n';
import {SCALE_OPTIONS, automaticScaleLabel} from '../session/displayScale';

export type FieldKind = 'text' | 'password' | 'number' | 'multiline' | 'switch' | 'select';

export type ParameterField = {
  name: string;
  label: string;
  kind: FieldKind;
  description?: string;
  placeholder?: string;
  isRequired?: boolean;
  options?: {value: string; label: string}[];
  /** The value of a switch that is on; guacd's `true` by default. */
  onValue?: string;
  /** Set when a new connection takes this protocol. */
  defaultValue?: string;
  /**
   * Where the field is shown in the form; omitted means the primary
   * Connection tab.
   */
  section?: 'security' | 'display' | 'visual-effects' | 'input';
};

export type Protocol = {
  value: string;
  label: string;
  fields: ParameterField[];
};

/** guacd uses the protocol's standard port when none is given. */
const port = (defaultPort: number, t: TranslateFn): ParameterField => ({
  name: 'port',
  label: t('connections.protocols.port'),
  kind: 'number',
  placeholder: String(defaultPort),
});

export function getProtocols(t: TranslateFn = translate): Protocol[] {
  const hostname: ParameterField = {
    name: 'hostname',
    label: t('connections.protocols.hostname'),
    kind: 'text',
    placeholder: '192.168.0.10',
    isRequired: true,
  };
  const username: ParameterField = {name: 'username', label: t('common.username'), kind: 'text'};
  const password: ParameterField = {
    name: 'password',
    label: t('common.password'),
    kind: 'password',
    description: t('connections.protocols.passwordDescription'),
  };

  /** What users may do in a session; every protocol has these. */
  const inputRestrictions: ParameterField[] = [
    {
      name: 'read-only',
      label: t('connections.protocols.readOnly'),
      kind: 'switch',
      description: t('connections.protocols.readOnlyDescription'),
      section: 'input',
    },
    {
      name: 'disable-copy',
      label: t('connections.protocols.disableCopy'),
      kind: 'switch',
      description: t('connections.protocols.disableCopyDescription'),
      section: 'input',
    },
    {
      name: 'disable-paste',
      label: t('connections.protocols.disablePaste'),
      kind: 'switch',
      description: t('connections.protocols.disablePasteDescription'),
      section: 'input',
    },
  ];

  /**
   * Desktop effects an RDP connection asks the server to turn off unless
   * these are set; on, they store guacd's `true`, off they store nothing.
   */
  const rdpVisualEffects: ParameterField[] = [
    {
      name: 'enable-wallpaper',
      label: t('connections.protocols.rdp.wallpaper'),
      description: t('connections.protocols.rdp.wallpaperDesc'),
    },
    {
      name: 'enable-theming',
      label: t('connections.protocols.rdp.theming'),
      description: t('connections.protocols.rdp.themingDesc'),
    },
    {
      name: 'enable-font-smoothing',
      label: t('connections.protocols.rdp.fontSmoothing'),
      description: t('connections.protocols.rdp.fontSmoothingDesc'),
    },
    {
      name: 'enable-full-window-drag',
      label: t('connections.protocols.rdp.fullWindowDrag'),
      description: t('connections.protocols.rdp.fullWindowDragDesc'),
    },
    {
      name: 'enable-desktop-composition',
      label: t('connections.protocols.rdp.composition'),
      description: t('connections.protocols.rdp.compositionDesc'),
    },
    {
      name: 'enable-menu-animations',
      label: t('connections.protocols.rdp.menuAnimations'),
      description: t('connections.protocols.rdp.menuAnimationsDesc'),
    },
  ].map(field => ({
    ...field,
    kind: 'switch',
    section: 'visual-effects',
  }));

  const protocols: Protocol[] = [
    {
      value: 'vnc',
      label: 'VNC',
      fields: [
        hostname,
        port(5900, t),
        {...username, description: t('connections.protocols.vncUsernameDescription')},
        password,
      ],
    },
    {
      value: 'rdp',
      label: 'RDP',
      fields: [
        hostname,
        port(3389, t),
        username,
        {name: 'domain', label: t('connections.protocols.rdp.domain'), kind: 'text'},
        password,
        {
          name: 'security',
          label: t('connections.protocols.rdp.security'),
          kind: 'select',
          section: 'security',
          options: [
            {value: 'any', label: t('connections.protocols.rdp.security.any')},
            {value: 'nla', label: t('connections.protocols.rdp.security.nla')},
            {value: 'nla-ext', label: t('connections.protocols.rdp.security.nlaExt')},
            {value: 'tls', label: t('connections.protocols.rdp.security.tls')},
            {value: 'rdp', label: t('connections.protocols.rdp.security.rdp')},
            {value: 'vmconnect', label: t('connections.protocols.rdp.security.vmconnect')},
          ],
        },
        {
          name: 'ignore-cert',
          label: t('connections.protocols.rdp.ignoreCert'),
          kind: 'switch',
          description: t('connections.protocols.rdp.ignoreCertDesc'),
          section: 'security',
        },
        {
          name: 'resize-method',
          label: t('connections.protocols.rdp.resizeMethod'),
          kind: 'switch',
          description: t('connections.protocols.rdp.resizeMethodDesc'),
          onValue: 'display-update',
          defaultValue: 'display-update',
          section: 'display',
        },
        {
          name: 'dpi',
          label: t('connections.protocols.rdp.dpi'),
          kind: 'select',
          description: t('connections.protocols.rdp.dpiDesc'),
          placeholder: automaticScaleLabel(t),
          options: SCALE_OPTIONS,
          section: 'display',
        },
        ...rdpVisualEffects,
        {
          name: 'server-layout',
          label: t('connections.protocols.rdp.serverLayout'),
          kind: 'select',
          description: t('connections.protocols.rdp.serverLayoutDesc'),
          section: 'input',
          options: [
            {value: 'en-us-qwerty', label: t('connections.protocols.rdp.layout.enUs')},
            {value: 'ko-kr-qwerty', label: t('connections.protocols.rdp.layout.koKr')},
            {value: 'failsafe', label: t('connections.protocols.rdp.layout.failsafe')},
          ],
        },
      ],
    },
    {
      value: 'ssh',
      label: 'SSH',
      fields: [
        hostname,
        port(22, t),
        username,
        password,
        {
          name: 'private-key',
          label: t('connections.protocols.ssh.privateKey'),
          kind: 'multiline',
          placeholder: '-----BEGIN OPENSSH PRIVATE KEY-----',
        },
        {name: 'passphrase', label: t('connections.protocols.ssh.passphrase'), kind: 'password'},
        {
          name: 'font-size',
          label: t('connections.protocols.ssh.fontSize'),
          kind: 'number',
          section: 'display',
        },
      ],
    },
    {
      value: 'telnet',
      label: 'Telnet',
      fields: [
        hostname,
        port(23, t),
        username,
        password,
        {
          name: 'font-size',
          label: t('connections.protocols.ssh.fontSize'),
          kind: 'number',
          section: 'display',
        },
      ],
    },
    {
      value: 'kubernetes',
      label: 'Kubernetes',
      fields: [
        hostname,
        port(8080, t),
        {
          name: 'namespace',
          label: t('connections.protocols.k8s.namespace'),
          kind: 'text',
          placeholder: 'default',
        },
        {name: 'pod', label: t('connections.protocols.k8s.pod'), kind: 'text'},
        {name: 'container', label: t('connections.protocols.k8s.container'), kind: 'text'},
        {name: 'use-ssl', label: t('connections.protocols.k8s.useSsl'), kind: 'switch', section: 'security'},
        {
          name: 'ignore-cert',
          label: t('connections.protocols.rdp.ignoreCert'),
          kind: 'switch',
          section: 'security',
        },
      ],
    },
  ];

  return protocols.map(protocol => ({
    ...protocol,
    fields: [...protocol.fields, ...inputRestrictions],
  }));
}

export const PROTOCOLS: Protocol[] = getProtocols();

export function protocolInfo(value: string, t: TranslateFn = translate): Protocol {
  const protocols = getProtocols(t);
  return protocols.find(p => p.value === value) ?? protocols[0];
}

export function protocolLabel(value: string): string {
  return PROTOCOLS.find(p => p.value === value)?.label ?? value.toUpperCase();
}
