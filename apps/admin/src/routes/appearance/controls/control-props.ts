import type { AppearanceField, AppearanceValue } from "./types"

export interface ControlProps {
  field: AppearanceField
  value: AppearanceValue | undefined
  error?: string
  onChange: (value: AppearanceValue) => void
}
