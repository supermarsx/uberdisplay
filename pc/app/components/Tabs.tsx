"use client";

// Tabs: a row of tabs over one panel. Left and Right move between tabs and choose the one
// they land on, Home and End go to the first and last. The chosen tab has a gold underline
// that slides to it; with reduced motion it is simply there.

import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";

export type TabItem<V extends string = string> = {
  value: V;
  label: string;
  /** Shown as a badge after the label. */
  count?: number;
  /** A dot that says something new is behind this tab; `dotLabel` is what a screen reader hears. */
  dot?: boolean;
  dotLabel?: string;
  disabled?: boolean;
};

export function Tabs<V extends string = string>({
  label,
  tabs,
  value,
  onChange,
  children,
  className,
}: {
  /** What the tabs choose between, for screen readers. */
  label: string;
  tabs: Array<TabItem<V>>;
  value: V;
  onChange: (value: V) => void;
  /** The content of the chosen tab. */
  children: ReactNode;
  className?: string;
}) {
  const base = useId();
  const list = useRef<HTMLDivElement>(null);
  const [line, setLine] = useState<{ left: number; width: number } | null>(null);
  const tabId = (tab: V) => `${base}-tab-${tab}`;
  const panelId = `${base}-panel`;

  // The underline sits under the chosen tab and follows it when the row is resized.
  const measure = () => {
    const chosen = list.current?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]');
    if (chosen) {
      setLine((current) =>
        current && current.left === chosen.offsetLeft && current.width === chosen.offsetWidth
          ? current
          : { left: chosen.offsetLeft, width: chosen.offsetWidth }
      );
    }
  };
  useLayoutEffect(measure);
  useEffect(() => {
    const element = list.current;
    if (!element || typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const move = (from: number, step: number) => {
    const count = tabs.length;
    for (let tried = 1; tried <= count; tried += 1) {
      const next = tabs[(from + step * tried + count * tried) % count];
      if (!next.disabled) {
        onChange(next.value);
        list.current?.querySelector<HTMLElement>(`[id="${tabId(next.value)}"]`)?.focus();
        return;
      }
    }
  };

  return (
    <div className={`tabs${className ? ` ${className}` : ""}`}>
      <div className="tab-list" role="tablist" aria-label={label} ref={list}>
        {tabs.map((tab, index) => {
          const selected = tab.value === value;
          return (
            <button
              key={tab.value}
              id={tabId(tab.value)}
              className="tab"
              type="button"
              role="tab"
              aria-selected={selected}
              aria-controls={panelId}
              tabIndex={selected ? 0 : -1}
              disabled={tab.disabled}
              onClick={() => onChange(tab.value)}
              onKeyDown={(event) => {
                if (event.key === "ArrowRight") {
                  event.preventDefault();
                  move(index, 1);
                } else if (event.key === "ArrowLeft") {
                  event.preventDefault();
                  move(index, -1);
                } else if (event.key === "Home") {
                  event.preventDefault();
                  move(-1, 1);
                } else if (event.key === "End") {
                  event.preventDefault();
                  move(tabs.length, -1);
                }
              }}
            >
              <span>{tab.label}</span>
              {tab.count !== undefined && <span className="tab-count">{tab.count}</span>}
              {tab.dot && (
                <span className="tab-dot" role="img" aria-label={tab.dotLabel ?? "Something new"} title={tab.dotLabel ?? "Something new"} />
              )}
            </button>
          );
        })}
        {line && <span className="tab-line" aria-hidden="true" style={{ transform: `translateX(${line.left}px)`, width: line.width }} />}
      </div>
      {/* Keyed by tab, so the content of a newly chosen tab eases in. */}
      <div className="tab-panel" role="tabpanel" id={panelId} aria-labelledby={tabId(value)} tabIndex={0} key={value}>
        {children}
      </div>
    </div>
  );
}
