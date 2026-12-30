import type { ReactNode } from 'react';

/** Board text outside the board: @handles in the same type as there, everything else as written. */
export function HandleText({ text }: { text: string }): ReactNode {
  return text.split(/(@[\w-]+)/g).map((part, i) =>
    i % 2 === 1 ? (
      <span key={i} className="lb-code">
        {part}
      </span>
    ) : (
      part
    ),
  );
}
