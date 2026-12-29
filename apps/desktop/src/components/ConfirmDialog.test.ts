import { describe, expect, it } from 'vitest';
import { resolveDialogActionIndex } from './ConfirmDialog';

describe('resolveDialogActionIndex', () => {
  it('switches between Cancel (0) and Confirm (1) with Left/Right without wrapping onto Confirm', () => {
    expect(resolveDialogActionIndex(0, 'ArrowRight', 2)).toBe(1);
    expect(resolveDialogActionIndex(1, 'ArrowLeft', 2)).toBe(0);
    expect(resolveDialogActionIndex(0, 'ArrowLeft', 2)).toBe(0);
    expect(resolveDialogActionIndex(1, 'ArrowRight', 2)).toBe(1);
    expect(resolveDialogActionIndex(1, 'Home', 2)).toBe(0);
    expect(resolveDialogActionIndex(0, 'End', 2)).toBe(1);
    expect(resolveDialogActionIndex(0, 'Enter', 2)).toBeNull();
  });
});
