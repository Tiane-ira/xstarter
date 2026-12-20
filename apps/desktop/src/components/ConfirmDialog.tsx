import { useEffect, useId, useRef } from 'react';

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
 * Native modal <dialog> following modern web guidance:
 * - Opened via showModal() (no role="dialog" or aria-modal needed)
 * - autofocus on safe Cancel action
 * - Reads & resets dialog.returnValue on close
 */
export function ConfirmDialog({ request, onDismiss }: ConfirmDialogProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const titleId = useId();

  useEffect(() => {
    const el = dialogRef.current;
    if (!el) return;
    if (request && !el.open) {
      el.showModal();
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

  return (
    <dialog ref={dialogRef} className="xs-dialog" aria-labelledby={titleId}>
      {request && (
        <form method="dialog" className="xs-dialog-form">
          <h1 id={titleId} className="xs-dialog-title">
            {request.title}
          </h1>
          <p className="xs-dialog-message">{request.message}</p>
          <div className="xs-dialog-actions">
            <button type="submit" value="cancel" className="btn-secondary" autoFocus>
              {request.cancelLabel ?? '取消'}
            </button>
            <button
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
