import { useCallback, useEffect, useRef, useState, type RefCallback } from 'react';

/** Closer than this to the end counts as reading the newest text. */
const NEAR_PX = 96;

/**
 * Keeps a chat at its newest line while the reader is there, and leaves them alone once
 * they scroll up to read something.
 *
 * `scrollRef` goes on the scrolling box and `contentRef` on what grows inside it.
 * A welcome screen (`data-welcome`) inside is read from the top.
 */
export function useStickToBottom(resetKey: string | null) {
  const boxRef = useRef<HTMLDivElement | null>(null);
  const stuck = useRef(true);
  const lastTop = useRef(0);
  const [away, setAway] = useState(false);

  const toBottom = useCallback((behavior: ScrollBehavior = 'auto') => {
    const box = boxRef.current;
    if (!box) return;
    stuck.current = true;
    setAway(false);
    box.scrollTo({ top: box.scrollHeight, behavior });
  }, []);

  // Another conversation opens at its end.
  useEffect(() => {
    stuck.current = true;
    setAway(false);
  }, [resetKey]);

  // Both sizes matter: the text grows, and the box shrinks when the composer gets taller.
  const sizes = useRef<ResizeObserver | null>(null);
  const watchSize = useCallback((el: Element) => {
    sizes.current ??= new ResizeObserver(() => {
      const box = boxRef.current;
      if (!box) return;
      if (stuck.current && !box.querySelector('[data-welcome]')) box.scrollTop = box.scrollHeight;
      // Content that got shorter moves the box up by itself: that is not the reader.
      lastTop.current = box.scrollTop;
    });
    const ro = sizes.current;
    ro.observe(el);
    return () => ro.unobserve(el);
  }, []);

  const cleanScroll = useRef<(() => void) | null>(null);
  const scrollRef: RefCallback<HTMLDivElement> = useCallback((box) => {
    cleanScroll.current?.();
    cleanScroll.current = null;
    boxRef.current = box;
    if (!box) return;
    lastTop.current = box.scrollTop;
    const onScroll = () => {
      const left = box.scrollHeight - box.scrollTop - box.clientHeight;
      // Only moving up lets go: growing text also leaves the end further away.
      if (left <= NEAR_PX) stuck.current = true;
      else if (box.scrollTop < lastTop.current) stuck.current = false;
      lastTop.current = box.scrollTop;
      setAway(!stuck.current && !box.querySelector('[data-welcome]'));
    };
    box.addEventListener('scroll', onScroll, { passive: true });
    const stopWatching = watchSize(box);
    cleanScroll.current = () => {
      box.removeEventListener('scroll', onScroll);
      stopWatching();
    };
  }, [watchSize]);

  const cleanSize = useRef<(() => void) | null>(null);
  const contentRef: RefCallback<HTMLDivElement> = useCallback((content) => {
    cleanSize.current?.();
    cleanSize.current = null;
    if (content) cleanSize.current = watchSize(content);
  }, [watchSize]);

  return { scrollRef, contentRef, away, toBottom };
}
