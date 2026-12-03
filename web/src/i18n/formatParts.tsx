import {Fragment, type ReactNode} from 'react';

/**
 * Splits a translated message template on `{name}` tokens and inserts matching
 * React nodes so translated sentences keep natural word order.
 */
export function formatParts(template: string, nodes: Record<string, ReactNode>): ReactNode[] {
  const parts = template.split(/(\{[a-zA-Z0-9_]+\})/g);
  return parts
    .filter(part => part !== '')
    .map((part, index) => {
      if (part.startsWith('{') && part.endsWith('}')) {
        const key = part.slice(1, -1);
        if (Object.prototype.hasOwnProperty.call(nodes, key)) {
          return <Fragment key={`${key}-${index}`}>{nodes[key]}</Fragment>;
        }
      }
      return <Fragment key={index}>{part}</Fragment>;
    });
}
