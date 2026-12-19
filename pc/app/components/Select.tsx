"use client";

// The app's dropdown. The webview draws the operating system's list for a native select, so
// no view uses one: this is a button that opens a themed list.
//
// Behaviour follows the "select-only combobox" pattern: focus stays on the trigger, the list
// is a listbox, and the highlighted option is named by aria-activedescendant. Keys: Down, Up,
// Home, End, Page Up, Page Down, Enter, Space, Escape, Tab, and typing the start of a label.
// The list is drawn in a portal with fixed position, so a scrolling card or a dialog cannot
// clip it; it opens upward when there is more room there and never leaves the window.

import { createContext, useCallback, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";

export type SelectOption<V extends string = string> = {
  value: V;
  label: string;
  /** A second, smaller line under the label in the list. */
  description?: string;
  disabled?: boolean;
  /** Options with the same group are listed under one heading, in the order they first appear. */
  group?: string;
};

/** Set by `Field`: the id of the visible label, so a control inside can name itself by it. */
export const FieldLabelContext = createContext<string | null>(null);

type Placement = { left: number; top?: number; bottom?: number; width: number; maxHeight: number; up: boolean };

const GAP = 4;
const EDGE = 8;

export function Select<V extends string = string>({
  value,
  options,
  onChange,
  disabled,
  placeholder = "Choose",
  className,
  id,
  invalid,
  "aria-label": ariaLabel,
  "aria-labelledby": ariaLabelledBy,
}: {
  value: V | "";
  options: Array<SelectOption<V>>;
  onChange: (value: V) => void;
  disabled?: boolean;
  /** Shown when `value` matches no option. */
  placeholder?: string;
  className?: string;
  id?: string;
  invalid?: boolean;
  "aria-label"?: string;
  "aria-labelledby"?: string;
}) {
  const fieldLabel = useContext(FieldLabelContext);
  const baseId = useId();
  const listId = `${baseId}-list`;
  const valueId = `${baseId}-value`;
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const [placement, setPlacement] = useState<Placement | null>(null);
  const typed = useRef({ text: "", at: 0 });

  const selectedIndex = options.findIndex((option) => option.value === value);
  const selected = selectedIndex >= 0 ? options[selectedIndex] : null;

  // Groups in the order they first appear; ungrouped options come first.
  const sections = useMemo(() => {
    const out: Array<{ group: string | null; items: Array<{ option: SelectOption<V>; index: number }> }> = [];
    options.forEach((option, index) => {
      const group = option.group ?? null;
      let section = out.find((candidate) => candidate.group === group);
      if (!section) {
        section = { group, items: [] };
        out.push(section);
      }
      section.items.push({ option, index });
    });
    return out;
  }, [options]);

  /** The next option that can be chosen from `from` in direction `step`, or -1. */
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
    const viewportWidth = window.innerWidth;
    const viewportHeight = window.innerHeight;
    const below = viewportHeight - rect.bottom - GAP - EDGE;
    const above = rect.top - GAP - EDGE;
    const wanted = Math.min(list.current?.scrollHeight ?? 320, 360);
    const up = below < Math.min(wanted, 160) && above > below;
    const width = Math.min(Math.max(rect.width, 160), viewportWidth - 2 * EDGE);
    const left = Math.min(Math.max(EDGE, rect.left), viewportWidth - EDGE - width);
    setPlacement({
      left,
      width,
      up,
      maxHeight: Math.max(96, Math.min(360, up ? above : below)),
      ...(up ? { bottom: viewportHeight - rect.top + GAP } : { top: rect.bottom + GAP }),
    });
  }, []);

  const openList = useCallback(
    (preferred?: number) => {
      if (disabled) {
        return;
      }
      const start = preferred ?? (selectedIndex >= 0 && !options[selectedIndex].disabled ? selectedIndex : nextEnabled(0, 1));
      setActive(start);
      setOpen(true);
    },
    [disabled, selectedIndex, options, nextEnabled]
  );

  const close = useCallback(() => {
    setOpen(false);
    setPlacement(null);
  }, []);

  const choose = useCallback(
    (index: number) => {
      const option = options[index];
      if (!option || option.disabled) {
        return;
      }
      close();
      if (option.value !== value) {
        onChange(option.value);
      }
    },
    [options, value, onChange, close]
  );

  // Place the list before it is painted, and keep it in place while things move.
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

  // A press outside closes the list; focus is left where the press put it.
  useEffect(() => {
    if (!open) {
      return;
    }
    const onDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && (trigger.current?.contains(target) || list.current?.contains(target))) {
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

  // Keep the highlighted option in view.
  useEffect(() => {
    if (open && active >= 0 && placement) {
      document.getElementById(`${baseId}-opt-${active}`)?.scrollIntoView({ block: "nearest" });
    }
  }, [open, active, placement, baseId]);

  // A list that became disabled or lost its options closes.
  useEffect(() => {
    if (open && (disabled || options.length === 0)) {
      close();
    }
  }, [open, disabled, options.length, close]);

  const typeAhead = (key: string): number => {
    const now = Date.now();
    const buffer = now - typed.current.at > 600 ? key : typed.current.text + key;
    typed.current = { text: buffer, at: now };
    const needle = buffer.toLowerCase();
    // One repeated letter steps through the options that start with it.
    const stepping = needle.length > 1 && needle.split("").every((letter) => letter === needle[0]);
    const probe = stepping ? needle[0] : needle;
    const from = stepping || needle.length === 1 ? (active >= 0 ? active : selectedIndex) + 1 : Math.max(0, active);
    for (let offset = 0; offset < options.length; offset += 1) {
      const index = (from + offset + options.length) % options.length;
      const option = options[index];
      if (!option.disabled && option.label.toLowerCase().startsWith(probe)) {
        return index;
      }
    }
    return -1;
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>) => {
    if (disabled || event.altKey && event.key !== "ArrowDown" && event.key !== "ArrowUp") {
      return;
    }
    const { key } = event;
    if (!open) {
      if (key === "ArrowDown" || key === "ArrowUp" || key === "Enter" || key === " ") {
        event.preventDefault();
        openList();
      } else if (key === "Home") {
        event.preventDefault();
        openList(nextEnabled(0, 1));
      } else if (key === "End") {
        event.preventDefault();
        openList(nextEnabled(options.length - 1, -1));
      } else if (key.length === 1 && !event.ctrlKey && !event.metaKey) {
        const index = typeAhead(key);
        if (index >= 0) {
          event.preventDefault();
          openList(index);
        }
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
        move(event.altKey ? active : nextEnabled(active + 1, 1));
        break;
      case "ArrowUp":
        if (event.altKey) {
          event.preventDefault();
          choose(active);
        } else {
          move(nextEnabled(active - 1, -1));
        }
        break;
      case "Home":
        move(nextEnabled(0, 1));
        break;
      case "End":
        move(nextEnabled(options.length - 1, -1));
        break;
      case "PageDown":
        move(nextEnabled(Math.min(options.length - 1, active + 8), 1) >= 0 ? nextEnabled(Math.min(options.length - 1, active + 8), 1) : nextEnabled(options.length - 1, -1));
        break;
      case "PageUp":
        move(nextEnabled(Math.max(0, active - 8), -1) >= 0 ? nextEnabled(Math.max(0, active - 8), -1) : nextEnabled(0, 1));
        break;
      case "Enter":
      case " ":
        event.preventDefault();
        if (key === " " && Date.now() - typed.current.at < 600 && typed.current.text) {
          move(typeAhead(" "));
        } else {
          choose(active);
        }
        break;
      case "Escape":
        // Closes the list only: a dialog around it stays open.
        event.preventDefault();
        event.stopPropagation();
        close();
        break;
      case "Tab":
        // Focus moves on; the value is left as it was.
        close();
        break;
      default:
        if (key.length === 1 && !event.ctrlKey && !event.metaKey) {
          move(typeAhead(key));
        }
    }
  };

  const labelledBy = ariaLabelledBy ?? (ariaLabel ? undefined : fieldLabel ?? undefined);
  // Inside a modal dialog the page behind is inert, so the list has to live in the dialog.
  const portalTarget = typeof document === "undefined" ? null : trigger.current?.closest("dialog") ?? document.body;

  return (
    <>
      <button
        ref={trigger}
        id={id}
        type="button"
        role="combobox"
        className={`select${className ? ` ${className}` : ""}`}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={listId}
        aria-activedescendant={open && active >= 0 ? `${baseId}-opt-${active}` : undefined}
        aria-label={ariaLabel}
        aria-labelledby={labelledBy ? `${labelledBy} ${valueId}` : undefined}
        aria-invalid={invalid || undefined}
        disabled={disabled}
        data-open={open || undefined}
        onClick={() => (open ? close() : openList())}
        onKeyDown={onKeyDown}
      >
        <span id={valueId} className={`select-value${selected ? "" : " placeholder"}`}>
          {selected ? selected.label : placeholder}
        </span>
        <svg className="select-chevron" viewBox="0 0 12 12" width="12" height="12" aria-hidden="true">
          <path d="M2.5 4.5 6 8l3.5-3.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      </button>
      {open &&
        portalTarget &&
        createPortal(
          <div
            ref={list}
            id={listId}
            role="listbox"
            className={`select-list${placement?.up ? " up" : ""}`}
            aria-label={ariaLabel}
            aria-labelledby={labelledBy}
            tabIndex={-1}
            style={
              placement
                ? { left: placement.left, top: placement.top, bottom: placement.bottom, minWidth: placement.width, maxHeight: placement.maxHeight }
                : { visibility: "hidden", left: 0, top: 0 }
            }
            // Keep focus on the trigger: a press in the list must not blur it.
            onMouseDown={(event) => event.preventDefault()}
          >
            {sections.map((section) => {
              const rows = section.items.map(({ option, index }) => (
                <div
                  key={option.value}
                  id={`${baseId}-opt-${index}`}
                  role="option"
                  className="select-option"
                  aria-selected={index === selectedIndex}
                  aria-disabled={option.disabled || undefined}
                  data-active={index === active || undefined}
                  onPointerMove={() => !option.disabled && index !== active && setActive(index)}
                  onClick={(event) => {
                    // The list may sit inside a label; the click must not reach it.
                    event.preventDefault();
                    event.stopPropagation();
                    choose(index);
                  }}
                >
                  <svg className="select-tick" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                    {index === selectedIndex && (
                      <path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
                    )}
                  </svg>
                  <span className="select-option-text">
                    <span>{option.label}</span>
                    {option.description && <small>{option.description}</small>}
                  </span>
                </div>
              ));
              return section.group ? (
                <div key={`group-${section.group}`} role="group" aria-label={section.group} className="select-group">
                  <div className="select-group-label" aria-hidden="true">
                    {section.group}
                  </div>
                  {rows}
                </div>
              ) : (
                rows
              );
            })}
          </div>,
          portalTarget
        )}
    </>
  );
}
