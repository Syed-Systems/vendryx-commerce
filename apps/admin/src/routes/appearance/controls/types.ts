export type TokenType =
  | "color"
  | "range"
  | "select"
  | "font"
  | "text"
  | "richtext"
  | "image"
  | "url"
  | "boolean"

export type AppearanceValue = string | number | boolean | null
export type AppearanceValues = Record<string, AppearanceValue>

export interface ThemeToken {
  id: string
  label: string
  type: TokenType
  default?: AppearanceValue
  min?: number
  max?: number
  unit?: string | null
  options?: string[]
  max_length?: number
}

export interface ThemeSection {
  type: string
  settings: ThemeToken[]
}

export interface ThemeSchema {
  schema_version?: number
  id: string
  name: string
  tokens: ThemeToken[]
  sections?: Record<string, ThemeSection[]>
}

export interface ThemeSummary {
  id: string
  name: string
  schema: ThemeSchema
}

export interface AppearanceDocument {
  theme_id: string | null
  values: AppearanceValues
}

export interface AppearanceField {
  path: string
  token: ThemeToken
  sectionType?: string
  groupKey: string
}

export function getAppearanceFields(schema: ThemeSchema): AppearanceField[] {
  const tokenFields = schema.tokens.map((token) => ({
    path: token.id,
    token,
    groupKey: "theme",
  }))

  const sectionFields = Object.entries(schema.sections ?? {}).flatMap(
    ([sectionName, sections]) =>
      sections.flatMap((section, index) =>
        section.settings.map((token) => ({
          path: section.type + "." + token.id,
          token,
          sectionType: section.type,
          groupKey: sectionName + "." + index,
        }))
      )
  )

  return [...tokenFields, ...sectionFields]
}

export function getDefaultAppearanceValues(schema: ThemeSchema): AppearanceValues {
  return getAppearanceFields(schema).reduce<AppearanceValues>((values, field) => {
    if (field.token.default !== undefined && field.token.default !== null) {
      values[field.path] = field.token.default
    }
    return values
  }, {})
}

export function getAppearanceValues(
  schema: ThemeSchema,
  savedValues: AppearanceValues
): AppearanceValues {
  const defaults = getDefaultAppearanceValues(schema)
  const declaredPaths = new Set(getAppearanceFields(schema).map((field) => field.path))

  for (const [path, value] of Object.entries(savedValues)) {
    if (declaredPaths.has(path)) {
      defaults[path] = value
    }
  }

  return defaults
}
