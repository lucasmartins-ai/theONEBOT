import { Fragment, memo, useMemo, useState, type ReactNode } from 'react';
import { Check, Copy } from 'lucide-react';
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
          className="break-all font-mono text-[0.9em] lb-text-accent"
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
        <em key={idx++} className="italic lb-text-muted">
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
          className="break-all underline underline-offset-2 lb-text-accent"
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
    <div className="neu-well my-2.5 w-full max-w-full overflow-hidden rounded-xl">
      <div className="flex items-center justify-between border-b border-[var(--lb-border)] bg-[var(--lb-well)] px-3 py-1.5 font-mono text-2xs lb-text-muted">
        <span className="truncate uppercase tracking-wider">{lang || 'code'}</span>
        <button
          type="button"
          onClick={handleCopy}
          className="inline-flex shrink-0 items-center gap-1 rounded-md px-2 py-0.5 text-2xs transition hover:bg-[var(--lb-surface-hi)]"
        >
          {copied ? <Check className="h-3 w-3 text-emerald-400" /> : <Copy className="h-3 w-3" />}
          <span>{copied ? t('copied') : t('copy')}</span>
        </button>
      </div>
      <pre className="max-w-full overflow-x-auto p-3 font-mono text-[12.5px] leading-relaxed [overscroll-behavior-x:contain]">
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
          ? 'mt-3 mb-1.5 text-base font-semibold text-[var(--lb-text)]'
          : level === 2
            ? 'mt-2.5 mb-1 text-[15px] font-semibold text-[var(--lb-text)]'
            : 'mt-2 mb-1 text-sm font-semibold text-[color:var(--lb-gold-hi)]';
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
          className="my-2 border-l-2 border-[color:var(--lb-accent)]/50 pl-3 text-[13.5px] italic text-[var(--lb-text-muted)]"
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
        <ul key={`ul-${i}`} className="my-1.5 list-disc space-y-1 pl-5 text-[14.5px] leading-relaxed">
          {items.map((item, idx) => (
            <li key={idx} className="marker:text-[color:var(--lb-accent)]/70">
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
          className="my-1.5 list-decimal space-y-1 pl-5 text-[14.5px] leading-relaxed"
        >
          {items.map((item, idx) => (
            <li key={idx} className="marker:font-mono marker:text-xs marker:text-[color:var(--lb-accent)]/70">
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
      <p key={`p-${i}`} className="my-1.5 break-words [overflow-wrap:anywhere] text-[14.5px] leading-relaxed">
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
    <div className="min-w-0 max-w-full overflow-x-hidden break-words [overflow-wrap:anywhere]">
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
