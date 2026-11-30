import type { ControlProps } from "./control-props"
import { BooleanControl } from "./boolean-control"
import { ColorControl } from "./color-control"
import { FontControl } from "./font-control"
import { ImageControl } from "./image-control"
import { RangeControl } from "./range-control"
import { RichtextControl } from "./richtext-control"
import { SelectControl } from "./select-control"
import { TextControl } from "./text-control"
import { UrlControl } from "./url-control"

export function TokenControl(props: ControlProps) {
  switch (props.field.token.type) {
    case "color":
      return <ColorControl {...props} />
    case "range":
      return <RangeControl {...props} />
    case "select":
      return <SelectControl {...props} />
    case "font":
      return <FontControl {...props} />
    case "text":
      return <TextControl {...props} />
    case "richtext":
      return <RichtextControl {...props} />
    case "image":
      return <ImageControl {...props} />
    case "url":
      return <UrlControl {...props} />
    case "boolean":
      return <BooleanControl {...props} />
    default:
      return null
  }
}

export { getAppearanceFields, getAppearanceValues } from "./types"
export type { AppearanceDocument, AppearanceField, AppearanceValues, ThemeSchema, ThemeSummary } from "./types"
