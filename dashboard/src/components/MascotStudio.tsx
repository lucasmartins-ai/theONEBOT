import { useState, type ReactNode } from 'react';
import { Eye } from 'lucide-react';
import { RingEye } from './RingEye';
import { asciiText, exportAnsi, exportPng, exportSheet } from '../mascot/forge/exportMascot';
import { EYES, FORGE_STATES, METALS, stateLabel, type ForgeState } from '../mascot/forge/model';
import { useT } from '../i18n';
import { mascotMsg } from '../i18n/messages/mascot';
import { mascotPrefs, useMascotStyle } from '../mascot/mascotPrefs';

const METAL_KEY = {
  gold: 'metalGold',
  rose: 'metalRose',
  silver: 'metalSilver',
  obsidian: 'metalObsidian',
} as const;
const EYE_KEY = { amber: 'eyeAmber', green: 'eyeGreen', blue: 'eyeBlue', violet: 'eyeViolet' } as const;

/**
 * Theme Studio section for the theONEBOT mascot: metal, eye colour, inscription glow,
 * personality, forge or terminal mode, a state preview and the exports. Saved in this
 * browser (mascotPrefs), applied live to every mascot on screen.
 */
export function MascotStudio() {
  const t = useT(mascotMsg);
  const style = useMascotStyle();
  const [state, setState] = useState<ForgeState>('idle');
  const [copied, setCopied] = useState(false);

  const copy = () => {
    void navigator.clipboard
      ?.writeText(asciiText(state, style))
      .then(() => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      })
      .catch(() => undefined);
  };

  return (
    <section className="neu-card space-y-4 p-4 sm:p-5">
      <div className="flex items-center gap-2">
        <Eye className="h-4 w-4 lb-text-accent" />
        <h3 className="font-mono text-xs font-semibold uppercase tracking-[0.14em]">{t('studioTitle')}</h3>
      </div>
      <div className="grid grid-cols-1 gap-5 md:grid-cols-[minmax(0,240px)_1fr]">
        <div className="flex flex-col items-center gap-2">
          <div className="neu-well flex w-full items-center justify-center rounded-2xl py-3">
            <RingEye state={state} size={200} label={t('previewLabel', { state: stateLabel(state) })} />
          </div>
          <div className="flex items-end gap-3">
            <RingEye state={state} size={40} label="" />
            <RingEye state={state} size={24} label="" />
          </div>
        </div>
        <div className="min-w-0 space-y-3">
          <Chips
            label={t('stateLabel')}
            value={state}
            options={FORGE_STATES.map((s) => [s, stateLabel(s)])}
            onChange={setState}
          />
          <Chips
            label={t('styleLabel')}
            value={style.mode}
            options={[
              ['ink', t('styleInk')],
              ['eye', t('styleEye')],
              ['forge', t('styleForge')],
              ['terminal', t('styleTerminal')],
            ]}
            onChange={(mode) => mascotPrefs.set({ mode })}
          />
          {/* The inked ring is drawn in its own colours: these shape the ones drawn in code. */}
          {style.mode !== 'ink' && (
            <>
          <Chips
            label={t('metalLabel')}
            value={style.metal}
            options={(Object.keys(METALS) as (keyof typeof METALS)[]).map((k) => [k, t(METAL_KEY[k])])}
            onChange={(metal) => mascotPrefs.set({ metal })}
            swatch={(k) => METALS[k].stops[2]}
          />
          <Chips
            label={t('eyeLabel')}
            value={style.eye}
            options={(Object.keys(EYES) as (keyof typeof EYES)[]).map((k) => [k, t(EYE_KEY[k])])}
            onChange={(eye) => mascotPrefs.set({ eye })}
            swatch={(k) => EYES[k].hex}
          />
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <Range
              label={t('glowLabel')}
              value={style.glow}
              shown={`${Math.round(style.glow * 100)}%`}
              onChange={(glow) => mascotPrefs.set({ glow })}
            />
            <Range
              label={t('restlessLabel')}
              value={style.restless}
              shown={style.restless < 0.34 ? t('restlessCalm') : style.restless < 0.67 ? t('restlessAlert') : t('restlessRestless')}
              onChange={(restless) => mascotPrefs.set({ restless })}
            />
          </div>
            </>
          )}
          <div className="space-y-1.5">
            <span className="lb-text-muted block font-mono text-2xs">{t('exportLabel')}</span>
            <div className="flex flex-wrap gap-2">
              <ActionButton onClick={() => void exportPng(state, style)}>PNG 512</ActionButton>
              <ActionButton onClick={() => void exportSheet(style)}>{t('exportSheet')}</ActionButton>
              <ActionButton onClick={() => exportAnsi(state, style)}>{t('exportAnsi')}</ActionButton>
              <ActionButton onClick={copy}>{copied ? t('copied') : t('copyText')}</ActionButton>
              <ActionButton onClick={() => mascotPrefs.reset()}>{t('resetDefault')}</ActionButton>
            </div>
            <p className="lb-text-dim text-2xs">
              {t('ansNoteBefore')} <code className="font-mono">cat</code> {t('ansNoteAfter')}
            </p>
          </div>
        </div>
      </div>
    </section>
  );
}

function Chips<T extends string>({
  label,
  value,
  options,
  onChange,
  swatch,
}: {
  label: string;
  value: T;
  options: [T, string][];
  onChange: (v: T) => void;
  swatch?: (v: T) => string;
}) {
  return (
    <div className="min-w-0 space-y-1.5">
      <span className="lb-text-muted block font-mono text-2xs">{label}</span>
      <div className="flex flex-wrap gap-1.5" role="radiogroup" aria-label={label}>
        {options.map(([v, l]) => (
          <button
            key={v}
            type="button"
            role="radio"
            aria-checked={value === v}
            onClick={() => onChange(v)}
            className={`inline-flex min-h-[32px] pointer-coarse:min-h-[44px] items-center gap-1.5 rounded-lg px-2.5 py-1 font-mono text-2xs transition ${
              value === v ? 'neu-active font-semibold' : 'neu-well lb-text-muted'
            }`}
          >
            {swatch && (
              <span aria-hidden="true" className="h-2.5 w-2.5 rounded-full" style={{ background: swatch(v) }} />
            )}
            {l}
          </button>
        ))}
      </div>
    </div>
  );
}

function Range({
  label,
  value,
  shown,
  onChange,
}: {
  label: string;
  value: number;
  shown: string;
  onChange: (v: number) => void;
}) {
  return (
    <label className="block space-y-1">
      <div className="flex items-center justify-between font-mono text-2xs">
        <span className="lb-text-muted">{label}</span>
        <span className="lb-text-accent tabular-nums">{shown}</span>
      </div>
      <input
        type="range"
        min={0}
        max={1}
        step={0.05}
        value={value}
        onChange={(e) => onChange(Number(e.target.value))}
        className="w-full cursor-pointer"
      />
    </label>
  );
}

function ActionButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className="neu-well min-h-[34px] pointer-coarse:min-h-[44px] rounded-lg px-3 py-1.5 font-mono text-2xs transition hover:brightness-110"
    >
      {children}
    </button>
  );
}
