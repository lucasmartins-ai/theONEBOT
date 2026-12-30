import { Fragment, memo, useMemo, useState, type ReactNode } from 'react';
import { CheckIcon, CopyIcon } from './icons/OnebotIcons';
import { useT } from '../i18n';
import { common } from '../i18n/messages/common';

interface Block {
  type: 'code' | 'text';
  lang?: string;
  content: string;
}

function splitCodeFences(input: string): Block[] {
  const blocks: Block[] = [];
  const fenceRegex = /```([a-zA-Z0-9_+-]*)\n?([\s\S]*?)```/g;
  let lastIdx = 0;
  let match: RegExpExecArray | null;

  while ((match = fenceRegex.exec(input)) !== null) {
    if (match.index > lastIdx) {
      blocks.push({ type: 'text', content: input.slice(lastIdx, match.index) });
    }
    blocks.push({
      type: 'code',
      lang: match[1] || undefined,
      content: match[2].replace(/\n$/, ''),
    });
    lastIdx = match.index + match[0].length;
  }

  if (lastIdx < input.length) {
    blocks.push({ type: 'text', content: input.slice(lastIdx) });
  }
  return blocks;
}

function renderInline(text: string): ReactNode[] {
  // Tokenize inline code, bold, italic, and safe http(s) links (supporting balanced parens).
  const pattern =
    /(`[^`\n]+`|\*\*[^*\n]+\*\*|\*[^*\n]+\*|\[([^\]]+)\]\((https?:\/\/(?:[^\s()]|\([^\s()]*\))+)\))/g;
  const out: ReactNode[] = [];
  let last = 0;
  let idx = 0;
  let m: RegExpExecArray | null;

  while ((m = pattern.exec(text)) !== null) {
    if (m.index > last) {
      out.push(text.slice(last, m.index));
    }
    const token = m[0];
    if (token.startsWith('`')) {
      out.push(
        <code
          key={idx++}
          className="lb-inline-code"
        >
          {token.slice(1, -1)}
        </code>,
      );
    } else if (token.startsWith('**')) {
      out.push(
        <strong key={idx++} className="font-semibold lb-text">
          {token.slice(2, -2)}
        </strong>,
      );
    } else if (token.startsWith('*')) {
      out.push(
        <em key={idx++} className="italic">
          {token.slice(1, -1)}
        </em>,
      );
    } else if (m[2] && m[3]) {
      out.push(
        <a
          key={idx++}
          href={m[3]}
          target="_blank"
          rel="noreferrer noopener"
          className="break-all underline decoration-[var(--lb-text-dim)] underline-offset-[3px] hover:decoration-current"
        >
          {m[2]}
        </a>,
      );
    }
    last = m.index + token.length;
  }

  if (last < text.length) {
    out.push(text.slice(last));
  }
  return out;
}

function CodeBlock({ lang, content }: { lang?: string; content: string }) {
  const t = useT(common);
  const [copied, setCopied] = useState(false);

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(content);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      // clipboard unavailable
    }
  };

  return (
    <div className="my-3.5 w-full max-w-full overflow-hidden rounded-[10px] bg-[var(--lb-code-bg)]">
      <div className="flex items-center justify-between pt-1 pr-1 pl-3.5 text-2xs lb-text-dim">
        <span className="truncate">{lang || 'code'}</span>
        <button
          type="button"
          onClick={handleCopy}
          className="lb-quiet-btn !min-h-[28px] !text-2xs pointer-coarse:!min-h-[44px]"
        >
          {copied ? <CheckIcon className="h-4 w-4" /> : <CopyIcon className="h-4 w-4" />}
          <span>{copied ? t('copied') : t('copy')}</span>
        </button>
      </div>
      <pre className="max-w-full overflow-x-auto px-3.5 pt-1 pb-3.5 font-mono text-[13px] leading-relaxed [overscroll-behavior-x:contain]">
        <code>{content}</code>
      </pre>
    </div>
  );
}

const isTableRow = (line: string | undefined): line is string => /^\s*\|.*\|\s*$/.test(line ?? '');
const isTableRule = (line: string | undefined) => isTableRow(line) && /^[\s|:-]+$/.test(line) && line.includes('-');

/** Cells of a `| a | b |` line; `\\|` is a literal bar. */
function tableCells(line: string): string[] {
  return line
    .trim()
    .slice(1, -1)
    .split(/(?<!\\)\|/)
    .map((c) => c.trim().replaceAll('\\|', '|'));
}

function TextBlock({ content }: { content: string }) {
  const lines = content.split('\n');
  const nodes: ReactNode[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (!trimmed) {
      i++;
      continue;
    }

    // Headings
    const heading = trimmed.match(/^(#{1,3})\s+(.+)$/);
    if (heading) {
      const level = heading[1].length;
      const cls =
        level === 1
          ? 'mt-5 mb-1.5 text-lg font-semibold text-[var(--lb-text)]'
          : level === 2
            ? 'mt-4 mb-1 text-base font-semibold text-[var(--lb-text)]'
            : 'mt-3 mb-1 text-[15px] font-semibold text-[var(--lb-text)]';
      nodes.push(
        <div key={`h-${i}`} className={cls}>
          {renderInline(heading[2])}
        </div>,
      );
      i++;
      continue;
    }

    // Blockquote
    if (trimmed.startsWith('> ')) {
      const quoteLines: string[] = [];
      while (i < lines.length && lines[i].trim().startsWith('> ')) {
        quoteLines.push(lines[i].trim().slice(2));
        i++;
      }
      nodes.push(
        <blockquote
          key={`q-${i}`}
          className="my-3 border-l-2 border-[var(--lb-border-strong)] pl-3.5 text-[var(--lb-text-muted)]"
        >
          {quoteLines.map((ql, qi) => (
            <Fragment key={qi}>
              {qi > 0 && <br />}
              {renderInline(ql)}
            </Fragment>
          ))}
        </blockquote>,
      );
      continue;
    }

    // Table: a header line followed by its |---| rule
    if (isTableRow(line) && isTableRule(lines[i + 1])) {
      const head = tableCells(line);
      const rows: string[][] = [];
      i += 2;
      while (isTableRow(lines[i])) {
        rows.push(tableCells(lines[i]));
        i++;
      }
      nodes.push(
        <div key={`t-${i}`} className="lb-table">
          <table>
            <thead>
              <tr>
                {head.map((c, ci) => (
                  <th key={ci}>{renderInline(c)}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((r, ri) => (
                <tr key={ri}>
                  {head.map((_, ci) => (
                    <td key={ci}>{renderInline(r[ci] ?? '')}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>,
      );
      continue;
    }

    // Bullet list
    if (/^[-*•]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*•]\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^[-*•]\s+/, ''));
        i++;
      }
      nodes.push(
        <ul key={`ul-${i}`} className="my-3 list-disc space-y-1.5 pl-5">
          {items.map((item, idx) => (
            <li key={idx} className="pl-0.5 marker:text-[color:var(--lb-text-dim)]">
              {renderInline(item)}
            </li>
          ))}
        </ul>,
      );
      continue;
    }

    // Numbered list
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i].trim())) {
        items.push(lines[i].trim().replace(/^\d+\.\s+/, ''));
        i++;
      }
      nodes.push(
        <ol
          key={`ol-${i}`}
          className="my-3 list-decimal space-y-1.5 pl-6"
        >
          {items.map((item, idx) => (
            <li key={idx} className="pl-0.5 marker:text-[color:var(--lb-text-dim)]">
              {renderInline(item)}
            </li>
          ))}
        </ol>,
      );
      continue;
    }

    // Regular paragraph (consume contiguous normal lines)
    const para: string[] = [];
    while (
      i < lines.length &&
      lines[i].trim() &&
      !/^(#{1,3})\s+/.test(lines[i].trim()) &&
      !lines[i].trim().startsWith('> ') &&
      !/^[-*•]\s+/.test(lines[i].trim()) &&
      !/^\d+\.\s+/.test(lines[i].trim()) &&
      !(isTableRow(lines[i]) && isTableRule(lines[i + 1]))
    ) {
      para.push(lines[i]);
      i++;
    }
    nodes.push(
      <p key={`p-${i}`} className="my-3 break-words [overflow-wrap:anywhere] first:mt-0 last:mb-0">
        {para.map((pl, pi) => (
          <Fragment key={pi}>
            {pi > 0 && <br />}
            {renderInline(pl)}
          </Fragment>
        ))}
      </p>,
    );
  }

  return <>{nodes}</>;
}

export const MarkdownMessage = memo(function MarkdownMessage({ content }: { content: string }) {
  const blocks = useMemo(() => splitCodeFences(content), [content]);
  return (
    <div className="min-w-0 max-w-full overflow-x-hidden break-words text-[15px] leading-[1.6] [overflow-wrap:anywhere]">
      {blocks.map((block, idx) =>
        block.type === 'code' ? (
          <CodeBlock key={idx} lang={block.lang} content={block.content} />
        ) : (
          <TextBlock key={idx} content={block.content} />
        ),
      )}
    </div>
  );
});
