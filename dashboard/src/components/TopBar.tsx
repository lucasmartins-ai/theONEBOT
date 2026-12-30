import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import { useT } from '../i18n';
import { appMsg } from '../i18n/messages/app';
import { OperationsIcon } from './icons/OnebotIcons';
import type { QuietMenuItem } from './QuietMenu';

/**
 * The app has one bar. A view that goes deeper than the menu (a swarm, a project, a
 * conversation) writes its title and actions into that bar instead of stacking a second
 * header under it.
 */
export interface TopBarSlots {
  title: HTMLElement | null;
  actions: HTMLElement | null;
  /** Takes the bar over; the returned function gives it back. */
  claim: (onBack: (() => void) | null, backLabel: string | null) => () => void;
  openOperations: () => void;
}

const TopBarContext = createContext<TopBarSlots | null>(null);
export const TopBarProvider = TopBarContext.Provider;

const PHONE = '(max-width: 767px)';

/**
 * On a phone the bar of a deep view has room for its menu only, so Operations is the last
 * line of that menu. Wider screens keep the button and get nothing here.
 */
export function useOperationsItem(): QuietMenuItem[] {
  const t = useT(appMsg);
  const open = useContext(TopBarContext)?.openOperations;
  const [phone, setPhone] = useState(() => window.matchMedia(PHONE).matches);
  useEffect(() => {
    const query = window.matchMedia(PHONE);
    const update = () => setPhone(query.matches);
    update();
    query.addEventListener('change', update);
    return () => query.removeEventListener('change', update);
  }, []);
  if (!phone || !open) return [];
  return [{ key: 'operations', label: t('opsToggle'), icon: OperationsIcon, run: open }];
}

export function TopBarContent({
  children,
  actions,
  onBack,
  backLabel = null,
}: {
  children: ReactNode;
  actions?: ReactNode;
  /** Shows a back arrow. On a phone it takes the place of the menu button. */
  onBack?: () => void;
  backLabel?: string | null;
}) {
  const slots = useContext(TopBarContext);
  const claim = slots?.claim;
  const backRef = useRef(onBack);
  useEffect(() => {
    backRef.current = onBack;
  });
  const hasBack = Boolean(onBack);

  useLayoutEffect(() => {
    if (!claim) return;
    return claim(hasBack ? () => backRef.current?.() : null, backLabel);
  }, [claim, hasBack, backLabel]);

  if (!slots) return null;
  return (
    <>
      {slots.title && createPortal(children, slots.title)}
      {slots.actions && actions && createPortal(actions, slots.actions)}
    </>
  );
}
