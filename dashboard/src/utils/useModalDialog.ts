import { useEffect, useRef } from 'react';

/**
 * Manages an accessible native `<dialog>` modal using `showModal()` and includes
 * a pointer-position outside-click fallback for browsers lacking `closedby="any"` (Safari).
 */
export function useModalDialog(open: boolean, onClose: () => void) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;

    if (open) {
      if (!dlg.open) {
        dlg.showModal();
      }
    } else if (dlg.open) {
      dlg.close();
    }
  }, [open]);

  useEffect(() => {
    const dlg = dialogRef.current;
    if (!dlg) return;

    const handleClose = () => {
      dlg.returnValue = '';
      onCloseRef.current();
    };
    dlg.addEventListener('close', handleClose);

    // Progressive fallback for Safari which lacks HTMLDialogElement.prototype.closedBy.
    const needsFallback = !('closedBy' in HTMLDialogElement.prototype);
    let pressedOutside = false;
    const isOutside = (e: PointerEvent) => {
      const r = dlg.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    const onPointerDown = (e: PointerEvent) => {
      pressedOutside = isOutside(e);
    };
    const onPointerUp = (e: PointerEvent) => {
      if (pressedOutside && isOutside(e)) {
        dlg.close();
      }
      pressedOutside = false;
    };

    if (needsFallback) {
      dlg.addEventListener('pointerdown', onPointerDown);
      dlg.addEventListener('pointerup', onPointerUp);
    }

    return () => {
      dlg.removeEventListener('close', handleClose);
      if (needsFallback) {
        dlg.removeEventListener('pointerdown', onPointerDown);
        dlg.removeEventListener('pointerup', onPointerUp);
      }
    };
  }, []);

  return dialogRef;
}
