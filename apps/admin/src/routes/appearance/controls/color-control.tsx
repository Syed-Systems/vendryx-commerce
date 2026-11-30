import { ControlFrame, getControlId } from "./control-frame"
import type { ControlProps } from "./control-props"

export function ColorControl({ field, value, error, onChange }: ControlProps) {
  const color = typeof value === "string" ? value : "#000000"
  const pickerValue = /^#[0-9a-f]{6}$/i.test(color)
    ? color
    : /^#[0-9a-f]{8}$/i.test(color)
      ? color.slice(0, 7)
      : "#000000"
  const id = getControlId(field.path)

  return (
    <ControlFrame path={field.path} label={field.token.label} error={error}>
      <div className="flex items-center gap-x-3">
        <input
          id={id}
          type="color"
          value={pickerValue}
          onChange={(event) => onChange(event.currentTarget.value)}
          aria-invalid={Boolean(error)}
          aria-describedby={error ? id + "-error" : undefined}
          className="h-9 w-12 cursor-pointer rounded border border-ui-border-base bg-ui-bg-base p-1"
        />
        <span className="font-mono text-xs text-ui-fg-subtle">{color}</span>
      </div>
    </ControlFrame>
  )
}
