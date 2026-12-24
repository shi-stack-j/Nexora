import { useEffect, useId, useRef, useState } from "react";
import { ChevronDown } from "lucide-react";

export function Dropdown({
  label,
  hint,
  error,
  children,
  className = "",
  containerClassName = "",
  id,
  ...props
}) {
  const generatedId = useId();
  const selectId = id || generatedId;

  return (
    <div className={`ui-field ${containerClassName}`}>
      {label && (
        <label htmlFor={selectId} className="ui-field__label">
          {label}
        </label>
      )}
      <div className="ui-select-wrap">
        <select id={selectId} className={`ui-select ${className}`} {...props}>
          {children}
        </select>
        <ChevronDown
          size={14}
          strokeWidth={1.9}
          className="ui-select__chevron"
          aria-hidden="true"
        />
      </div>
      {error ? (
        <p className="ui-field__error">{error}</p>
      ) : (
        hint && <p className="ui-field__hint">{hint}</p>
      )}
    </div>
  );
}

export function DropdownMenu({ trigger, items = [] }) {
  const [open, setOpen] = useState(false);
  const ref = useRef(null);

  useEffect(() => {
    if (!open) return;
    const handleOutside = (e) => {
      if (ref.current && !ref.current.contains(e.target)) {
        setOpen(false);
      }
    };
    const handleKey = (e) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", handleOutside);
    document.addEventListener("keydown", handleKey);
    return () => {
      document.removeEventListener("mousedown", handleOutside);
      document.removeEventListener("keydown", handleKey);
    };
  }, [open]);

  return (
    <div className="ui-menu" ref={ref}>
      <div onClick={() => setOpen((v) => !v)}>{trigger}</div>
      {open && (
        <div className="ui-menu__panel" role="menu">
          {items.map((item, idx) => {
            if (item.divider) {
              return <div key={`div-${idx}`} className="ui-menu__divider" />;
            }
            const Icon = item.icon;
            return (
              <button
                key={item.label}
                type="button"
                role="menuitem"
                className="ui-menu__item"
                onClick={() => {
                  setOpen(false);
                  item.onClick?.();
                }}
              >
                {Icon && <Icon size={13} strokeWidth={1.85} aria-hidden="true" />}
                <span>{item.label}</span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
