import { ControlFrame, getControlId } from "./control-frame"
import type { ControlProps } from "./control-props"

export function RangeControl({ field, value, error, onChange }: ControlProps) {
  const { min = 0, max = 100 } = field.token
  const unit = field.token.unit ?? ""
  const numericValue = typeof value === "number" && Number.isFinite(value)
    ? Math.min(max, Math.max(min, value))
    : typeof field.token.default === "number"
      ? field.token.default
      : min
  const id = getControlId(field.path)

  return (
    <ControlFrame path={field.path} label={field.token.label} error={error}>
      <div className="flex items-center gap-x-3">
        <input
          id={id}
          type="range"
          min={min}
          max={max}
          step={1}
          value={numericValue}
          onChange={(event) => onChange(Number(event.currentTarget.value))}
          aria-invalid={Boolean(error)}
          aria-describedby={error ? id + "-error" : undefined}
          className="min-w-0 flex-1 accent-ui-fg-interactive"
        />
        <output htmlFor={id} className="min-w-12 text-right text-sm tabular-nums text-ui-fg-subtle">
          {numericValue}{unit}
        </output>
      </div>
    </ControlFrame>
  )
}
