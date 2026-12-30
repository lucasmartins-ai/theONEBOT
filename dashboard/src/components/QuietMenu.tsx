import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { CheckIcon, MoreIcon, type OnebotIcon } from './icons/OnebotIcons';

export interface QuietMenuItem {
  key: string;
  label: string;
  icon?: OnebotIcon;
  note?: string;
  danger?: boolean;
  disabled?: boolean;
  /** Set on choices: draws the tick and announces the state. */
  checked?: boolean;
  testId?: string;
  run: () => void;
}

/** Groups are separated by a hairline; a group may carry a short label. */
export interface QuietMenuGroup {
  label?: string;
  items: QuietMenuItem[];
}

// Touch text is larger, so the menu is wider there.
const menuWidth = () => (window.matchMedia('(pointer: coarse)').matches ? 284 : 248);
const EDGE = 8;
const FILTER_FROM = 10;

/** The one overflow menu: secondary actions live here, each with its name written out. */
export function QuietMenu({
  label,
  groups,
  trigger,
  iconOnly = !trigger,
  triggerClassName = 'lb-icon-btn',
  footer,
  filterLabel,
  testId,
}: {
  label: string;
  groups: QuietMenuGroup[];
  trigger?: ReactNode;
  /** The trigger has no words of its own, so it is announced by `label`. */
  iconOnly?: boolean;
  triggerClassName?: string;
  footer?: ReactNode;
  /** Long lists get a search field on top, named by this. */
  filterLabel?: string;
  testId?: string;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [place, setPlace] = useState<{ left: number; top: number; maxHeight: number } | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);

  useLayoutEffect(() => {
    if (!open) {
      setPlace(null);
      setQuery('');
      return;
    }
    const box = triggerRef.current?.getBoundingClientRect();
    const menu = menuRef.current;
    if (!box || !menu) return;
    const width = menu.offsetWidth;
    const height = menu.scrollHeight + 2;
    const below = window.innerHeight - box.bottom - EDGE - 4;
    const above = box.top - EDGE - 4;
    const goUp = height > below && above > below;
    const maxHeight = Math.max(120, goUp ? above : below);
    const shown = Math.min(height, maxHeight);
    setPlace({
      left: Math.min(
        Math.max(EDGE, box.right - width),
        Math.max(EDGE, window.innerWidth - width - EDGE),
      ),
      top: goUp ? box.top - 4 - shown : box.bottom + 4,
      maxHeight,
    });
  }, [open]);

  // A hidden element takes no focus, so this waits for the menu to have its place.
  const placed = place !== null;
  useLayoutEffect(() => {
    if (!placed) return;
    // On a touch screen the search field would bring the keyboard up over the list.
    const first = window.matchMedia('(pointer: coarse)').matches
      ? 'button:not(:disabled)'
      : 'input, button:not(:disabled)';
    menuRef.current?.querySelector<HTMLElement>(first)?.focus({ preventScroll: true });
  }, [placed]);

  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node;
      if (menuRef.current?.contains(target) || triggerRef.current?.contains(target)) return;
      close();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        close();
        triggerRef.current?.focus();
        return;
      }
      if (e.key === 'Tab') {
        close();
        return;
      }
      if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
      const items = [
        ...(menuRef.current?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? []),
      ];
      if (items.length === 0) return;
      e.preventDefault();
      e.stopPropagation();
      const at = items.indexOf(document.activeElement as HTMLButtonElement);
      const step = e.key === 'ArrowDown' ? 1 : -1;
      items[at < 0 && step < 0 ? items.length - 1 : (at + step + items.length) % items.length].focus();
    };
    document.addEventListener('pointerdown', onPointerDown, true);
    document.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('resize', close);
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true);
      document.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('resize', close);
    };
  }, [open]);

  const searchable =
    filterLabel !== undefined && groups.reduce((n, g) => n + g.items.length, 0) > FILTER_FROM;
  const q = query.trim().toLowerCase();
  const shownGroups = groups
    .map((g) => (q ? { ...g, items: g.items.filter((i) => i.label.toLowerCase().includes(q)) } : g))
    .filter((g) => g.items.length > 0);
  if (shownGroups.length === 0 && !footer && !q) return null;
  const choice = shownGroups.some((g) => g.items.some((i) => i.checked !== undefined));

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={iconOnly ? label : undefined}
        title={label}
        data-testid={testId}
        onClick={() => setOpen((v) => !v)}
        className={triggerClassName}
      >
        {trigger ?? <MoreIcon size={18} />}
      </button>
      {open &&
        createPortal(
          <div
            ref={menuRef}
            role="menu"
            aria-label={label}
            className="lb-menu fixed z-[80] overflow-y-auto"
            style={{
              width: menuWidth(),
              left: place?.left ?? 0,
              top: place?.top ?? 0,
              maxHeight: place?.maxHeight,
              visibility: place ? 'visible' : 'hidden',
            }}
          >
            {searchable && (
              <input
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                aria-label={filterLabel}
                placeholder={filterLabel}
                className="lb-menu-search"
              />
            )}
            {shownGroups.map((group, gi) => (
              <div key={group.label ?? gi} role="group" aria-label={group.label}>
                {gi > 0 && <div className="lb-menu-sep" />}
                {group.label && <p className="lb-menu-label">{group.label}</p>}
                {group.items.map((item) => {
                  const Icon = item.icon;
                  return (
                    <button
                      key={item.key}
                      type="button"
                      role={item.checked === undefined ? 'menuitem' : 'menuitemradio'}
                      aria-checked={item.checked}
                      disabled={item.disabled}
                      data-testid={item.testId}
                      onClick={() => {
                        setOpen(false);
                        triggerRef.current?.focus({ preventScroll: true });
                        item.run();
                      }}
                      className={`lb-menu-item ${item.danger ? '!text-[var(--lb-danger)]' : ''}`}
                    >
                      {Icon && <Icon size={18} />}
                      <span className="min-w-0 flex-1 truncate">{item.label}</span>
                      {item.note && <span className="shrink-0 text-2xs lb-text-dim">{item.note}</span>}
                      {choice && item.checked && <CheckIcon size={16} />}
                    </button>
                  );
                })}
              </div>
            ))}
            {footer && (
              <>
                {shownGroups.length > 0 && <div className="lb-menu-sep" />}
                <div className="px-2.5 py-1.5 text-2xs leading-relaxed lb-text-dim">{footer}</div>
              </>
            )}
          </div>,
          document.body,
        )}
    </>
  );
}
