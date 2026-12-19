"use client";

// The app's multiple-choice dropdown: the same family as `Select` (a button that opens a themed
// list in a portal), for choosing any number of options. The chosen ones are shown as chips on
// the button, with "+N" for the ones that do not fit; the list has All and None.
//
// Behaviour follows the select-only combobox pattern with a multi-selectable listbox: focus
// stays on the button, the highlighted option is named by aria-activedescendant. Keys: Down,
// Up, Home, End move; Space and Enter turn the highlighted option on or off; Ctrl+A chooses
// all; Escape and Tab close.

import { useCallback, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { FieldLabelContext, type SelectOption } from "./Select";

type Placement = { left: number; top?: number; bottom?: number; width: number; maxHeight: number; up: boolean };

const GAP = 4;
const EDGE = 8;

export function MultiSelect<V extends string = string>({
  values,
  options,
  onChange,
  disabled,
  placeholder = "None",
  maxChips = 2,
  className,
  id,
  "aria-label": ariaLabel,
  "aria-labelledby": ariaLabelledBy,
}: {
  values: readonly V[];
  options: Array<SelectOption<V>>;
  /** The new choice, in the order of `options`. */
  onChange: (values: V[]) => void;
  disabled?: boolean;
  /** Shown when nothing is chosen. */
  placeholder?: string;
  /** Chips shown on the button before "+N". */
  maxChips?: number;
  className?: string;
  id?: string;
  "aria-label"?: string;
  "aria-labelledby"?: string;
}) {
  const fieldLabel = useContext(FieldLabelContext);
  const baseId = useId();
  const listId = `${baseId}-list`;
  const valueId = `${baseId}-value`;
  const trigger = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const [placement, setPlacement] = useState<Placement | null>(null);

  const chosen = options.filter((option) => values.includes(option.value));
  const enabled = options.filter((option) => !option.disabled);

  const emit = useCallback(
    (next: Set<V>) => {
      onChange(options.filter((option) => next.has(option.value)).map((option) => option.value));
    },
    [options, onChange]
  );

  const toggle = useCallback(
    (index: number) => {
      const option = options[index];
      if (!option || option.disabled) {
        return;
      }
      const next = new Set(values);
      if (next.has(option.value)) {
        next.delete(option.value);
      } else {
        next.add(option.value);
      }
      emit(next);
    },
    [options, values, emit]
  );

  const setAll = (on: boolean) => {
    // Disabled options keep their state.
    const next = new Set(values.filter((value) => options.some((option) => option.value === value && option.disabled)));
    if (on) {
      enabled.forEach((option) => next.add(option.value));
    }
    emit(next);
  };

  const nextEnabled = useCallback(
    (from: number, step: 1 | -1): number => {
      for (let index = from; index >= 0 && index < options.length; index += step) {
        if (!options[index].disabled) {
          return index;
        }
      }
      return -1;
    },
    [options]
  );

  const place = useCallback(() => {
    const element = trigger.current;
    if (!element) {
      return;
    }
    const rect = element.getBoundingClientRect();
    const below = window.innerHeight - rect.bottom - GAP - EDGE;
    const above = rect.top - GAP - EDGE;
    const wanted = Math.min(popup.current?.scrollHeight ?? 320, 360);
    const up = below < Math.min(wanted, 160) && above > below;
    const width = Math.min(Math.max(rect.width, 200), window.innerWidth - 2 * EDGE);
    const left = Math.min(Math.max(EDGE, rect.left), window.innerWidth - EDGE - width);
    setPlacement({
      left,
      width,
      up,
      maxHeight: Math.max(120, Math.min(360, up ? above : below)),
      ...(up ? { bottom: window.innerHeight - rect.top + GAP } : { top: rect.bottom + GAP }),
    });
  }, []);

  const close = useCallback(() => {
    setOpen(false);
    setPlacement(null);
  }, []);

  const openList = () => {
    if (disabled) {
      return;
    }
    setActive(nextEnabled(0, 1));
    setOpen(true);
  };

  useLayoutEffect(() => {
    if (!open) {
      return;
    }
    place();
    const onMove = () => place();
    window.addEventListener("resize", onMove);
    window.addEventListener("scroll", onMove, true);
    return () => {
      window.removeEventListener("resize", onMove);
      window.removeEventListener("scroll", onMove, true);
    };
  }, [open, place, options.length]);

  useEffect(() => {
    if (!open) {
      return;
    }
    const onDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && (trigger.current?.contains(target) || popup.current?.contains(target))) {
        return;
      }
      close();
    };
    const onBlur = () => close();
    document.addEventListener("pointerdown", onDown, true);
    window.addEventListener("blur", onBlur);
    return () => {
      document.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [open, close]);

  useEffect(() => {
    if (open && active >= 0 && placement) {
      document.getElementById(`${baseId}-opt-${active}`)?.scrollIntoView({ block: "nearest" });
    }
  }, [open, active, placement, baseId]);

  useEffect(() => {
    if (open && disabled) {
      close();
    }
  }, [open, disabled, close]);

  const onKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) {
      return;
    }
    const { key } = event;
    if (!open) {
      if (key === "ArrowDown" || key === "ArrowUp" || key === "Enter" || key === " ") {
        event.preventDefault();
        openList();
      }
      return;
    }
    const move = (index: number) => {
      event.preventDefault();
      if (index >= 0) {
        setActive(index);
      }
    };
    switch (key) {
      case "ArrowDown":
        move(nextEnabled(active + 1, 1));
        break;
      case "ArrowUp":
        move(nextEnabled(active - 1, -1));
        break;
      case "Home":
        move(nextEnabled(0, 1));
        break;
      case "End":
        move(nextEnabled(options.length - 1, -1));
        break;
      case "Enter":
      case " ":
        event.preventDefault();
        toggle(active);
        break;
      case "Escape":
        event.preventDefault();
        event.stopPropagation();
        close();
        break;
      case "Tab":
        close();
        break;
      default:
        if ((event.ctrlKey || event.metaKey) && key.toLowerCase() === "a") {
          event.preventDefault();
          setAll(enabled.some((option) => !values.includes(option.value)));
        }
    }
  };

  const labelledBy = ariaLabelledBy ?? (ariaLabel ? undefined : fieldLabel ?? undefined);
  const portalTarget = typeof document === "undefined" ? null : trigger.current?.closest("dialog") ?? document.body;
  const shown = chosen.slice(0, maxChips);
  const more = chosen.length - shown.length;
  const summary = chosen.length === 0 ? placeholder : chosen.map((option) => option.label).join(", ");

  return (
    <>
      <button
        ref={trigger}
        id={id}
        type="button"
        role="combobox"
        className={`select multi${className ? ` ${className}` : ""}`}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={listId}
        aria-activedescendant={open && active >= 0 ? `${baseId}-opt-${active}` : undefined}
        aria-label={ariaLabel}
        aria-labelledby={labelledBy ? `${labelledBy} ${valueId}` : undefined}
        title={summary}
        disabled={disabled}
        data-open={open || undefined}
        onClick={() => (open ? close() : openList())}
        onKeyDown={onKeyDown}
      >
        <span id={valueId} className={`select-value select-chips${chosen.length === 0 ? " placeholder" : ""}`}>
          <span className="sr-only">{summary}</span>
          {chosen.length === 0 ? (
            <span aria-hidden="true">{placeholder}</span>
          ) : (
            <>
              {shown.map((option) => (
                <span key={option.value} className="select-chip" aria-hidden="true">
                  {option.label}
                </span>
              ))}
              {more > 0 && (
                <span className="select-chip more" aria-hidden="true">
                  +{more}
                </span>
              )}
            </>
          )}
        </span>
        <svg className="select-chevron" viewBox="0 0 12 12" width="12" height="12" aria-hidden="true">
          <path d="M2.5 4.5 6 8l3.5-3.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      {open &&
        portalTarget &&
        createPortal(
          <div
            ref={popup}
            className={`select-list multi${placement?.up ? " up" : ""}`}
            style={
              placement
                ? { left: placement.left, top: placement.top, bottom: placement.bottom, minWidth: placement.width, maxHeight: placement.maxHeight }
                : { visibility: "hidden", left: 0, top: 0 }
            }
            onMouseDown={(event) => event.preventDefault()}
          >
            <div className="select-bulk">
              <button className="button small quiet" type="button" tabIndex={-1} disabled={enabled.every((option) => values.includes(option.value))} onClick={() => setAll(true)}>
                All
              </button>
              <button className="button small quiet" type="button" tabIndex={-1} disabled={chosen.length === 0} onClick={() => setAll(false)}>
                None
              </button>
            </div>
            <div id={listId} role="listbox" aria-multiselectable="true" aria-label={ariaLabel} aria-labelledby={labelledBy} tabIndex={-1}>
              {options.map((option, index) => {
                const on = values.includes(option.value);
                return (
                  <div
                    key={option.value}
                    id={`${baseId}-opt-${index}`}
                    role="option"
                    className="select-option"
                    aria-selected={on}
                    aria-disabled={option.disabled || undefined}
                    data-active={index === active || undefined}
                    onPointerMove={() => !option.disabled && index !== active && setActive(index)}
                    onClick={(event) => {
                      event.preventDefault();
                      event.stopPropagation();
                      setActive(index);
                      toggle(index);
                    }}
                  >
                    <span className={`select-box${on ? " on" : ""}`} aria-hidden="true">
                      {on && (
                        <svg viewBox="0 0 16 16" width="12" height="12">
                          <path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
                        </svg>
                      )}
                    </span>
                    <span className="select-option-text">
                      <span>{option.label}</span>
                      {option.description && <small>{option.description}</small>}
                    </span>
                  </div>
                );
              })}
            </div>
          </div>,
          portalTarget
        )}
    </>
  );
}
