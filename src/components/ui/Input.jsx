import { useId } from "react";

export function Input({
  label,
  hint,
  error,
  leadingIcon: LeadingIcon,
  trailing,
  className = "",
  containerClassName = "",
  type = "text",
  id,
  ...props
}) {
  const generatedId = useId();
  const inputId = id || generatedId;

  const inputClasses = [
    "ui-input",
    LeadingIcon ? "ui-input--has-leading" : "",
    trailing ? "ui-input--has-trailing" : "",
    error ? "ui-input--error" : "",
    className,
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={`ui-field ${containerClassName}`}>
      {label && (
        <div className="ui-field__label-row">
          <label htmlFor={inputId} className="ui-field__label">
            {label}
          </label>
        </div>
      )}
      <div className="ui-input-wrap">
        {LeadingIcon && (
          <span className="ui-input__leading">
            <LeadingIcon size={14} strokeWidth={1.85} aria-hidden="true" />
          </span>
        )}
        <input
          id={inputId}
          type={type}
          className={inputClasses}
          autoComplete="off"
          autoCorrect="off"
          autoCapitalize="none"
          spellCheck={false}
          writingsuggestions="false"
          {...props}
        />
        {trailing && <span className="ui-input__trailing">{trailing}</span>}
      </div>
      {error ? (
        <p className="ui-field__error">{error}</p>
      ) : (
        hint && <p className="ui-field__hint">{hint}</p>
      )}
    </div>
  );
}
