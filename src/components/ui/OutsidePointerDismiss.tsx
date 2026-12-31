import { useEffect, useRef, type RefObject } from 'react';

interface OutsidePointerDismissProps {
  open: boolean;
  refs: Array<RefObject<HTMLElement | null>>;
  onDismiss: (shouldClose: boolean) => void;
}

/**
 * Headless UI's built-in outside-click handler closes on `pointerup`, which
 * Tauri's `data-tauri-drag-region` native window drag can swallow on `mousedown`.
 * Listening to `pointerdown` in capture phase guarantees clicking anywhere in
 * the app (including the draggable titlebar) closes menus and popovers reliably.
 */
export function OutsidePointerDismiss({
  open,
  refs,
  onDismiss,
}: OutsidePointerDismissProps) {
  const onDismissRef = useRef(onDismiss);
  onDismissRef.current = onDismiss;
  const refsRef = useRef(refs);
  refsRef.current = refs;

  useEffect(() => {
    if (!open) {
      onDismissRef.current(false);
      return;
    }

    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (!target) return;
      if (refsRef.current.some((r) => r.current?.contains(target))) return;
      onDismissRef.current(true);
    };

    document.addEventListener('pointerdown', onPointerDown, true);
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true);
    };
  }, [open]);

  return null;
}
