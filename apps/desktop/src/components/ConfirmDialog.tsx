import { useEffect, useId, useRef, type KeyboardEvent } from 'react';

export interface ConfirmDialogRequest {
  title: string;
  message: string;
  confirmLabel?: string;
  cancelLabel?: string;
  destructive?: boolean;
  onConfirm: () => Promise<void> | void;
}

interface ConfirmDialogProps {
  request: ConfirmDialogRequest | null;
  onDismiss: () => void;
}

/**
 * Pure helper for Left/Right/Home/End button selection inside a two-action dialog.
 * Clamps at both ends so pressing ArrowLeft repeatedly always stays on the safe Cancel button.
 */
export function resolveDialogActionIndex(
  currentIndex: number,
  key: string,
  count: number,
): number | null {
  if (count <= 0) return null;
  if (key === 'ArrowLeft') return Math.max(0, currentIndex - 1);
  if (key === 'ArrowRight') return Math.min(count - 1, currentIndex + 1);
  if (key === 'Home') return 0;
  if (key === 'End') return count - 1;
  return null;
}

/**
 * Native modal <dialog> following modern web guidance:
 * - Opened via showModal() (no role="dialog" or aria-modal needed)
 * - autofocus on safe Cancel action, with Left/Right arrow switching to Confirm
 * - Light-dismiss via closedby="any" (+ pointer fallback where unsupported)
 * - Reads & resets dialog.returnValue on close
 */
export function ConfirmDialog({ request, onDismiss }: ConfirmDialogProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);
  const confirmBtnRef = useRef<HTMLButtonElement | null>(null);
  const titleId = useId();

  useEffect(() => {
    const el = dialogRef.current;
    if (!el) return;
    if (request && !el.open) {
      el.showModal();
      cancelBtnRef.current?.focus();
    } else if (!request && el.open) {
      el.close();
    }
  }, [request]);

  useEffect(() => {
    const el = dialogRef.current;
    if (!el) return;
    const handleClose = () => {
      const value = el.returnValue;
      el.returnValue = '';
      if (value === 'confirm' && request) {
        void request.onConfirm();
      }
      onDismiss();
    };
    el.addEventListener('close', handleClose);
    return () => el.removeEventListener('close', handleClose);
  }, [request, onDismiss]);

  // Fallback for click-outside light dismiss where <dialog closedby="any"> is unsupported
  useEffect(() => {
    const el = dialogRef.current;
    if (!el || 'closedBy' in HTMLDialogElement.prototype) return;
    let pressedOutside = false;
    const isOutside = (e: PointerEvent) => {
      const r = el.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    const onPointerDown = (e: PointerEvent) => {
      pressedOutside = isOutside(e);
    };
    const onPointerUp = (e: PointerEvent) => {
      if (pressedOutside && isOutside(e)) el.close();
      pressedOutside = false;
    };
    el.addEventListener('pointerdown', onPointerDown);
    el.addEventListener('pointerup', onPointerUp);
    return () => {
      el.removeEventListener('pointerdown', onPointerDown);
      el.removeEventListener('pointerup', onPointerUp);
    };
  }, []);

  const handleKeyDown = (e: KeyboardEvent<HTMLDialogElement>) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229) return;

    const buttons = [cancelBtnRef.current, confirmBtnRef.current].filter(
      (b): b is HTMLButtonElement => Boolean(b),
    );
    const activeIdx = buttons.findIndex((b) => b === document.activeElement);
    const nextIdx = resolveDialogActionIndex(activeIdx >= 0 ? activeIdx : 0, e.key, buttons.length);
    if (nextIdx !== null) {
      e.preventDefault();
      e.stopPropagation();
      buttons[nextIdx]?.focus();
      return;
    }

    // Prevent Escape / Enter / arrows from bubbling to parent launcher or view shortcuts
    if (
      e.key === 'Escape' ||
      e.key === 'Enter' ||
      e.key === 'ArrowUp' ||
      e.key === 'ArrowDown'
    ) {
      e.stopPropagation();
    }
  };

  return (
    <dialog
      ref={dialogRef}
      className="xs-dialog"
      aria-labelledby={titleId}
      onKeyDown={handleKeyDown}
      {...({ closedby: 'any' } as Record<string, unknown>)}
    >
      {request && (
        <form method="dialog" className="xs-dialog-form">
          <h1 id={titleId} className="xs-dialog-title">
            {request.title}
          </h1>
          <p className="xs-dialog-message">{request.message}</p>
          <div className="xs-dialog-actions">
            <button
              ref={cancelBtnRef}
              type="submit"
              value="cancel"
              className="btn-secondary"
              autoFocus
            >
              {request.cancelLabel ?? '取消'}
            </button>
            <button
              ref={confirmBtnRef}
              type="submit"
              value="confirm"
              className={request.destructive ? 'btn-danger' : 'btn-primary'}
            >
              {request.confirmLabel ?? '确认'}
            </button>
          </div>
        </form>
      )}
    </dialog>
  );
}
