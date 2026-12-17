import type { ReactNode } from "react";

/** One labelled row in a settings group: label (+ caption) on the left, control on the right. */
export function SettingRow({
  label,
  caption,
  children,
}: {
  label: string;
  caption?: string;
  children: ReactNode;
}) {
  return (
    <div className="atlas-settings-row">
      <div className="atlas-settings-row-text">
        <div className="atlas-settings-label">{label}</div>
        {caption ? <div className="atlas-settings-caption">{caption}</div> : null}
      </div>
      <div className="atlas-settings-control">{children}</div>
    </div>
  );
}

export function SettingsGroup({ title, children }: { title?: string; children: ReactNode }) {
  return (
    <section className="atlas-settings-group">
      {title ? <h2 className="atlas-settings-group-title">{title}</h2> : null}
      {children}
    </section>
  );
}

export function Toggle({
  checked,
  label,
  onChange,
}: {
  checked: boolean;
  label: string;
  onChange: (next: boolean) => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className={`atlas-settings-switch${checked ? " is-on" : ""}`}
      onClick={() => onChange(!checked)}
    >
      <span className="atlas-settings-switch-knob" />
    </button>
  );
}

export function Select<T extends string | number>({
  value,
  options,
  label,
  onChange,
}: {
  value: T;
  options: { value: T; label: string }[];
  label: string;
  onChange: (next: T) => void;
}) {
  const index = options.findIndex((o) => o.value === value);
  return (
    <select
      className="atlas-input atlas-settings-select"
      aria-label={label}
      value={index < 0 ? "" : String(index)}
      onChange={(e) => {
        const picked = options[Number(e.target.value)];
        if (picked) {
          onChange(picked.value);
        }
      }}
    >
      {index < 0 ? <option value="" disabled /> : null}
      {options.map((o, i) => (
        <option key={String(o.value)} value={String(i)}>
          {o.label}
        </option>
      ))}
    </select>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  label,
  onChange,
}: {
  value: T;
  options: { id: T; label: string }[];
  label: string;
  onChange: (next: T) => void;
}) {
  return (
    <div className="atlas-settings-segmented" role="radiogroup" aria-label={label}>
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          role="radio"
          aria-checked={o.id === value}
          className={`atlas-settings-segment${o.id === value ? " is-selected" : ""}`}
          onClick={() => onChange(o.id)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}
