import { useMemo } from 'react';
import { ARCHETYPE_INFO, archetypeArt, type Archetype, type Mood, type PixelArt } from '../mascot/crew';

/**
 * Pixel-art SVG at a whole-number scale: `--lb-px` is the CSS size of one sprite pixel,
 * so motion in index.css (`.lb-fellow`) moves by whole pixels and never smears them.
 */
function PixelSvg({
  art,
  label,
  className,
  style,
}: {
  art: PixelArt;
  label?: string;
  className: string;
  style?: React.CSSProperties;
}) {
  return (
    <svg
      className={`lb-bot-avatar lb-fellow ${className}`}
      width={art.size}
      height={art.size}
      viewBox={art.viewBox}
      shapeRendering="crispEdges"
      style={{ ...style, ['--lb-px' as string]: `${art.scale}px` }}
      role={label ? 'img' : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      dangerouslySetInnerHTML={{ __html: art.html }}
    />
  );
}

/**
 * One member of the crew. The markup comes from mascot/pixel.ts, built only from
 * typed enums and a clamped hue. At 40 px and below it is cropped to a head portrait.
 */
export function Fellow({
  archetype,
  hue,
  mood = 'idle',
  size = 40,
  label,
  className = '',
}: {
  archetype: Archetype;
  hue?: number;
  mood?: Mood;
  size?: number;
  /** Accessible name; decorative (hidden) when omitted. */
  label?: string;
  className?: string;
}) {
  const h = hue ?? ARCHETYPE_INFO[archetype].hue;
  const art = useMemo(() => archetypeArt(archetype, h, mood, size), [archetype, h, mood, size]);
  return <PixelSvg art={art} label={label} className={className} />;
}
