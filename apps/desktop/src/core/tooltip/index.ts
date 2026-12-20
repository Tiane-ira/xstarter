/**
 * Accessible hint popover & interestfor support following modern-web-guidance:
 * - Wires ARIA (`role="tooltip"`, `aria-describedby` / `aria-labelledby` / `aria-expanded`)
 *   upfront before loading polyfills, and re-runs cleanly for dynamic results.
 * - Conditionally loads `@oddbird/popover-polyfill` and `interestfor` ONLY when
 *   native support is missing.
 */

const ownedExpandedTriggers = new WeakSet<Element>();
const ownedDescribedByTriggers = new WeakSet<Element>();
let listenersAttached = false;
let polyfillsInitialized = false;

function normalizeText(value: string | null | undefined): string {
  return (value ?? '').replace(/\s+/g, ' ').trim();
}

function getAccessibleName(trigger: Element): string {
  const labelledBy = trigger.getAttribute('aria-labelledby');
  if (labelledBy) {
    const parts = labelledBy
      .split(/\s+/)
      .map((id) => document.getElementById(id)?.textContent ?? '')
      .join(' ');
    const normalized = normalizeText(parts);
    if (normalized) return normalized;
  }

  const ariaLabel = normalizeText(trigger.getAttribute('aria-label'));
  if (ariaLabel) return ariaLabel;

  let text = '';
  for (const node of trigger.childNodes) {
    if (node.nodeType === Node.TEXT_NODE) {
      text += ` ${node.textContent ?? ''}`;
    } else if (node.nodeType === Node.ELEMENT_NODE) {
      const el = node as Element;
      if (el.getAttribute('aria-hidden') === 'true') continue;
      if (el.tagName === 'IMG') {
        text += ` ${el.getAttribute('alt') ?? ''}`;
      } else {
        text += ` ${el.textContent ?? ''}`;
      }
    }
  }
  const normalizedText = normalizeText(text);
  if (normalizedText) return normalizedText;

  return normalizeText(trigger.getAttribute('title'));
}

function isPopoverOpen(el: Element): boolean {
  try {
    return el.matches(':popover-open');
  } catch {
    return el.classList.contains(':popover-open');
  }
}

function attachGlobalListeners(): void {
  if (listenersAttached || typeof document === 'undefined') return;
  listenersAttached = true;

  // `toggle` does not bubble; capture on document to keep `aria-expanded` in sync.
  document.addEventListener(
    'toggle',
    (event) => {
      const target = event.target;
      if (!(target instanceof HTMLElement) || !target.id) return;
      if (target.getAttribute('popover') !== 'hint') return;
      const open = isPopoverOpen(target);
      const selector = `[interestfor="${CSS.escape(target.id)}"]`;
      document.querySelectorAll(selector).forEach((trigger) => {
        if (ownedExpandedTriggers.has(trigger)) {
          trigger.setAttribute('aria-expanded', open ? 'true' : 'false');
        }
      });
    },
    true,
  );

  // When `popover="hint"` is unsupported (falls back to "manual"), switch toggletips
  // to `popover="auto"` in `beforetoggle` so click-opened toggletips still light-dismiss.
  const probe = document.createElement('div');
  if ('popover' in probe) {
    probe.popover = 'hint';
    if (probe.popover !== 'hint') {
      document.addEventListener(
        'beforetoggle',
        (event) => {
          const target = event.target;
          const toggleEvent = event as ToggleEvent;
          if (!(target instanceof HTMLElement) || !target.id) return;
          const isToggletip =
            target.getAttribute('popover') === 'hint' &&
            Boolean(document.querySelector(`[popovertarget="${CSS.escape(target.id)}"]`));
          if (toggleEvent.newState === 'open' && isToggletip) {
            target.popover = 'auto';
          }
        },
        true,
      );
    }
  }
}

/**
 * Wire ARIA semantics for all `[interestfor]` hint popovers within `root`.
 * Safe to call repeatedly as dynamic list items mount/update.
 */
export function wireHintTooltips(root: ParentNode | null = typeof document !== 'undefined' ? document : null): void {
  if (!root || typeof document === 'undefined') return;
  attachGlobalListeners();

  root.querySelectorAll<HTMLElement>('[interestfor]').forEach((trigger) => {
    const targetId = trigger.getAttribute('interestfor');
    if (!targetId) return;
    const hint = document.getElementById(targetId);
    if (!hint || hint.getAttribute('popover') !== 'hint') return;

    const hintText = normalizeText(hint.textContent);
    if (!hintText) return;

    const triggerName = getAccessibleName(trigger);
    if (triggerName && triggerName === hintText) return;

    if (!hint.hasAttribute('role')) {
      hint.setAttribute('role', 'tooltip');
    }

    if (!triggerName) {
      if (!trigger.hasAttribute('aria-labelledby')) {
        trigger.setAttribute('aria-labelledby', targetId);
      }
      return;
    }

    const activatesHint =
      trigger.getAttribute('popovertarget') === targetId ||
      trigger.getAttribute('commandfor') === targetId;

    if (activatesHint) {
      if (!trigger.hasAttribute('aria-expanded') || ownedExpandedTriggers.has(trigger)) {
        trigger.setAttribute('aria-expanded', isPopoverOpen(hint) ? 'true' : 'false');
        ownedExpandedTriggers.add(trigger);
      }
    } else if (!trigger.hasAttribute('aria-describedby') || ownedDescribedByTriggers.has(trigger)) {
      trigger.setAttribute('aria-describedby', targetId);
      ownedDescribedByTriggers.add(trigger);
    }
  });
}

/**
 * Initialize hint tooltip accessibility upfront and conditionally load polyfills
 * only when native Popover or Interest Invoker support is absent.
 */
export async function initTooltipSupport(): Promise<void> {
  if (typeof window === 'undefined' || typeof HTMLElement === 'undefined') return;
  wireHintTooltips(document);

  if (polyfillsInitialized) return;
  polyfillsInitialized = true;

  if (!Object.hasOwn(HTMLElement.prototype, 'popover')) {
    await import('@oddbird/popover-polyfill');
  }
  if (!('interestForElement' in HTMLButtonElement.prototype)) {
    await import('interestfor');
  }
}
