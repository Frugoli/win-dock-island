import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ChevronDown } from 'lucide-react';

export interface MenuOption<T extends string | number> {
  value: T;
  label: string;
}

interface MenuSelectProps<T extends string | number> {
  value: T;
  options: ReadonlyArray<MenuOption<T>>;
  onChange: (next: T) => void;
  /** Lets the island stay open while the menu is open (see useIslandInteraction `lockOpen`). */
  onOpenChange?: (open: boolean) => void;
  ariaLabel: string;
  /** `chip`: borderless text button (card headers). `field`: looks like a form input (Settings). */
  variant?: 'chip' | 'field';
  /** Extra classes for the trigger button, e.g. a max width. */
  className?: string;
}

const OPTION_HEIGHT_PX = 28;
const LIST_PADDING_PX = 8;

/**
 * Dropdown drawn inside the island shell. A native `<select>` opens its popup as a separate OS
 * window outside the transparent island window: moving onto it fires `mouseleave` and the panel
 * collapses before a value is picked. While open, `onOpenChange(true)` locks the panel open.
 */
export function MenuSelect<T extends string | number>({
  value,
  options,
  onChange,
  onOpenChange,
  ariaLabel,
  variant = 'chip',
  className = '',
}: MenuSelectProps<T>) {
  const [open, setOpen] = useState(false);
  const [dropUp, setDropUp] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const onOpenChangeRef = useRef(onOpenChange);
  onOpenChangeRef.current = onOpenChange;

  const setMenuOpen = (next: boolean) => {
    setOpen(next);
    onOpenChangeRef.current?.(next);
  };

  useEffect(() => {
    return () => {
      onOpenChangeRef.current?.(false);
    };
  }, []);

  // Open upward when the scroll area has no room below (the Monitor row near the bottom).
  useLayoutEffect(() => {
    if (!open) return;
    const button = buttonRef.current;
    if (!button) return;
    const area = button.closest('.island-scroll') ?? document.documentElement;
    const b = button.getBoundingClientRect();
    const a = area.getBoundingClientRect();
    const listH = options.length * OPTION_HEIGHT_PX + LIST_PADDING_PX;
    const below = a.bottom - b.bottom;
    const above = b.top - a.top;
    setDropUp(below < listH + 4 && above > below);
  }, [open, options.length]);

  useEffect(() => {
    if (!open) return;
    const selected = Math.max(0, options.findIndex((o) => o.value === value));
    optionRefs.current[selected]?.focus({ preventScroll: true });
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!open) return;

    const handlePointerDown = (e: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
    };

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        setMenuOpen(false);
        buttonRef.current?.focus({ preventScroll: true });
        return;
      }
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        const items = optionRefs.current.filter(Boolean) as HTMLButtonElement[];
        const at = items.indexOf(document.activeElement as HTMLButtonElement);
        const step = e.key === 'ArrowDown' ? 1 : -1;
        const nextIdx = at < 0 ? 0 : (at + step + items.length) % items.length;
        items[nextIdx]?.focus({ preventScroll: true });
        return;
      }
      if (e.key === 'Tab') setMenuOpen(false);
    };

    document.addEventListener('pointerdown', handlePointerDown);
    window.addEventListener('keydown', handleKeyDown, true);
    return () => {
      document.removeEventListener('pointerdown', handlePointerDown);
      window.removeEventListener('keydown', handleKeyDown, true);
    };
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  const currentLabel = options.find((o) => o.value === value)?.label ?? String(value);

  const buttonClass =
    variant === 'field'
      ? 'inline-flex items-center justify-between gap-1.5 min-w-0 max-w-full bg-black/50 border border-white/10 hover:border-white/20 rounded-lg px-2 py-1 text-[11px] text-zinc-100 transition-colors focus:outline-none focus-visible:border-antigravity'
      : 'inline-flex items-center gap-0.5 text-[11px] text-zinc-400 hover:text-zinc-100 px-1.5 py-0.5 rounded-md hover:bg-white/[0.06] transition-colors leading-none';

  return (
    <div ref={rootRef} className={`relative ${variant === 'field' ? 'min-w-0' : ''}`}>
      <button
        ref={buttonRef}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={`${ariaLabel}: ${currentLabel}`}
        onClick={() => setMenuOpen(!open)}
        className={`${buttonClass} ${className}`}
      >
        <span className="truncate">{currentLabel}</span>
        <ChevronDown className={`w-3 h-3 shrink-0 transition-transform ${open ? 'rotate-180' : ''}`} />
      </button>

      {open && (
        <div
          role="listbox"
          aria-label={ariaLabel}
          className={`absolute right-0 z-30 min-w-full w-max max-w-[260px] rounded-xl bg-[#1c1c20] ring-1 ring-white/[0.09] py-1 shadow-xl ${
            dropUp ? 'bottom-full mb-1' : 'top-full mt-1'
          }`}
        >
          {options.map((opt, i) => {
            const active = opt.value === value;
            return (
              <button
                key={String(opt.value)}
                ref={(el) => {
                  optionRefs.current[i] = el;
                }}
                type="button"
                role="option"
                aria-selected={active}
                onClick={() => {
                  if (!active) onChange(opt.value);
                  setMenuOpen(false);
                  buttonRef.current?.focus({ preventScroll: true });
                }}
                className={`block w-full text-left px-2.5 py-1.5 text-[11px] truncate transition-colors focus:outline-none focus-visible:bg-white/[0.08] ${
                  active
                    ? 'text-zinc-50 bg-white/[0.1] font-medium'
                    : 'text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.05]'
                }`}
              >
                {opt.label}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
