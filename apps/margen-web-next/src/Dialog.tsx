// Shared pieces of the reader's modal dialogs (Find and Appearance): the native modal `<dialog>`
// with Escape and backdrop dismissal, and a segmented radio group with arrow-key selection.
import { useLayoutEffect, useRef, type KeyboardEvent, type ReactNode, type RefObject } from 'react';

type ModalProps = {
  className: string;
  label: string;
  /** The id a trigger names with `aria-controls`. */
  id?: string;
  onClose: () => void;
  /** The caller's ref when it needs the element, such as to size it to the visual viewport. */
  dialogRef?: RefObject<HTMLDialogElement | null>;
  children: ReactNode;
};

/** A modal dialog: the page behind it is inert, Escape and a press on the backdrop close it. */
export function Modal({ className, label, id, onClose, dialogRef, children }: ModalProps) {
  const own = useRef<HTMLDialogElement>(null);
  const ref = dialogRef ?? own;
  // Opens before the parent's layout effects run, so they can move focus inside.
  useLayoutEffect(() => {
    const el = ref.current;
    if (el && !el.open) el.showModal();
  }, [ref]);
  return (
    <dialog
      ref={ref}
      id={id}
      className={className}
      aria-label={label}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onClick={(event) => {
        // A press on the backdrop, outside the panel, dismisses.
        if (event.target === ref.current) onClose();
      }}
    >
      {children}
    </dialog>
  );
}

export type Segment<T extends string> = { value: T; label: ReactNode; name?: string };

type SegmentedProps<T extends string> = {
  label: string;
  options: Segment<T>[];
  value: T;
  /** `keyboard` is true when the arrow keys picked the value, so the caller keeps focus here. */
  onChange: (value: T, keyboard: boolean) => void;
  className?: string;
};

/** A radio group drawn as segments: one tab stop, the arrow keys move and select. */
export function Segmented<T extends string>({ label, options, value, onChange, className }: SegmentedProps<T>) {
  const buttons = useRef<(HTMLButtonElement | null)[]>([]);
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>) => {
    const step = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[event.key];
    if (!step) return;
    event.preventDefault();
    const index = options.findIndex((option) => option.value === value);
    const next = (index + step + options.length) % options.length;
    onChange(options[next].value, true);
    buttons.current[next]?.focus();
  };
  return (
    <div className={className ? `segments ${className}` : 'segments'} role="radiogroup" aria-label={label}>
      {options.map((option, i) => (
        <button
          key={option.value}
          ref={(el) => {
            buttons.current[i] = el;
          }}
          type="button"
          role="radio"
          aria-checked={option.value === value}
          aria-label={option.name}
          tabIndex={option.value === value ? 0 : -1}
          onClick={() => onChange(option.value, false)}
          onKeyDown={onKeyDown}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
