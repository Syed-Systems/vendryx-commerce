import { ControlFrame, getControlId } from "./control-frame"
import type { ControlProps } from "./control-props"

export function ChoiceControl({ field, value, error, onChange }: ControlProps) {
  const options = field.token.options ?? []
  const selected = typeof value === "string"
    ? value
    : typeof field.token.default === "string"
      ? field.token.default
      : ""

  return (
    <ControlFrame path={field.path} label={field.token.label} error={error}>
      <select
        id={getControlId(field.path)}
        value={selected}
        onChange={(event) => onChange(event.currentTarget.value)}
        aria-invalid={Boolean(error)}
        aria-describedby={error ? getControlId(field.path) + "-error" : undefined}
        className="w-full rounded-md border border-ui-border-base bg-ui-bg-field px-3 py-2 text-sm text-ui-fg-base"
      >
        {options.map((option) => (
          <option key={option} value={option}>{option}</option>
        ))}
      </select>
    </ControlFrame>
  )
}
