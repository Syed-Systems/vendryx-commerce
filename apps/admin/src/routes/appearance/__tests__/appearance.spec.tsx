import { fireEvent, render, screen, waitFor, within } from "@testing-library/react"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { MemoryRouter } from "react-router-dom"
import { beforeEach, describe, expect, it, vi } from "vitest"

const { mockFetch } = vi.hoisted(() => ({ mockFetch: vi.fn() }))
vi.mock("../../../lib/client", () => ({ sdk: { client: { fetch: mockFetch } } }))

import { AppearanceView } from "../appearance-view"

type FixtureToken = {
  id: string
  type: string
  label: string
  [key: string]: unknown
}

type FixtureManifest = {
  schema_version: number
  id: string
  name: string
  tokens: FixtureToken[]
  sections: Record<string, Array<{ type: string; settings: FixtureToken[] }>>
}

const fixtureManifest = (): FixtureManifest => ({
  schema_version: 1,
  id: "fixture-theme",
  name: "Fixture Theme",
  tokens: [
    { id: "canvas", type: "color", default: "#F5F2EA", label: "Canvas color" },
    { id: "radius_card", type: "range", min: 0, max: 32, unit: "px", default: 12, label: "Card radius" },
    { id: "card_style", type: "select", options: ["soft", "outlined"], default: "soft", label: "Card style" },
    { id: "font_body", type: "font", options: ["inter", "playfair"], default: "inter", label: "Body font" },
    { id: "heading", type: "text", max_length: 80, default: "Made to last", label: "Heading" },
    { id: "description", type: "richtext", max_length: 180, default: "Thoughtful things.", label: "Description" },
    { id: "hero_image", type: "image", label: "Hero image" },
    { id: "shop_url", type: "url", default: "https://example.com", label: "Shop link" },
    { id: "show_badge", type: "boolean", default: true, label: "Show badge" },
  ],
  sections: {
    index: [
      {
        type: "hero",
        settings: [
          { id: "subheading", type: "text", max_length: 80, default: "A section setting", label: "Hero subheading" },
        ],
      },
    ],
  },
})

const activeAppearance = {
  theme_id: "fixture-theme",
  values: {},
}

let manifest: FixtureManifest
let appearance: { theme_id: string | null; values: Record<string, unknown> }
let putError: unknown = null
let previewFailure = false
let previewReplies: Array<Promise<{ html: string }>> = []

const configureApi = () => {
  mockFetch.mockImplementation((path: string, options: { method?: string; body?: unknown } = {}) => {
    if (path === "/admin/themes") {
      return Promise.resolve({
        themes: [{ id: manifest.id, name: manifest.name, schema: manifest }],
      })
    }

    if (path === "/admin/appearance/preview" && options.method === "POST") {
      const queuedPreview = previewReplies.shift()
      if (queuedPreview) return queuedPreview
      if (previewFailure) return Promise.reject(new Error("Preview service unavailable"))
      return Promise.resolve({
        html: "<!doctype html><html><body><h1>Fixture theme preview</h1></body></html>",
      })
    }

    if (path === "/admin/appearance" && options.method === "GET") {
      return Promise.resolve(appearance)
    }

    if (path === "/admin/appearance" && options.method === "PUT") {
      if (putError) return Promise.reject(putError)
      return Promise.resolve(options.body)
    }

    return Promise.reject(new Error("Unexpected API request"))
  })
}

const renderView = () => {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  })

  return render(
    <QueryClientProvider client={queryClient}>
      <MemoryRouter>
        <AppearanceView />
      </MemoryRouter>
    </QueryClientProvider>
  )
}

describe("Admin Appearance", () => {
  beforeEach(() => {
    manifest = fixtureManifest()
    appearance = activeAppearance
    putError = null
    previewFailure = false
    previewReplies = []
    mockFetch.mockReset()
    configureApi()
  })

  it.each([
    ["color", "Canvas color", "color"],
    ["range", "Card radius", "range"],
    ["select", "Card style", "select-one"],
    ["font", "Body font", "select-one"],
    ["text", "Heading", "text"],
    ["richtext", "Description", "textarea"],
    ["image", "Hero image", "file"],
    ["url", "Shop link", "url"],
    ["boolean", "Show badge", "checkbox"],
  ])("renders the %s control from the manifest", async (_type, label, controlType) => {
    renderView()

    const control = await screen.findByLabelText(label)
    const expectedTag = controlType === "textarea" ? "textarea" : controlType === "select-one" ? "select" : "input"
    expect(control.tagName.toLowerCase()).toBe(expectedTag)

    if (expectedTag === "input") {
      expect((control as HTMLInputElement).type).toBe(controlType)
    } else if (expectedTag === "select") {
      expect((control as HTMLSelectElement).type).toBe("select-one")
    }

    if (controlType === "range") {
      expect(screen.getByText("12px")).toBeTruthy()
    }
    if (label === "Heading") {
      expect((control as HTMLInputElement).maxLength).toBe(80)
    }
    if (label === "Description") {
      expect((control as HTMLTextAreaElement).maxLength).toBe(180)
    }
  })

  it("renders section settings after global tokens and uses the validator path", async () => {
    const { container } = renderView()

    await screen.findByLabelText("Hero subheading")
    const paths = Array.from(container.querySelectorAll("[data-appearance-path]"))
      .map((field) => field.getAttribute("data-appearance-path"))

    expect(paths).toEqual([
      "canvas",
      "radius_card",
      "card_style",
      "font_body",
      "heading",
      "description",
      "hero_image",
      "shop_url",
      "show_badge",
      "hero.subheading",
    ])
  })

  it("shows a 400 validation message under the control whose path matches", async () => {
    putError = {
      type: "invalid_data",
      errors: [{ path: "canvas", message: "Use a valid color." }],
    }
    renderView()

    const color = await screen.findByLabelText("Canvas color")
    fireEvent.change(color, { target: { value: "#010203" } })
    fireEvent.click(screen.getByRole("button", { name: /save appearance/i }))

    const field = await screen.findByTestId("appearance-field-canvas")
    expect(within(field).getByText("Use a valid color.")).toBeTruthy()
  })

  it("renders a token added to the fixture manifest without a new control branch", async () => {
    manifest = {
      ...manifest,
      tokens: [
        ...manifest.tokens,
        { id: "show_collection_count", type: "boolean", default: false, label: "Show collection count" },
      ],
    }

    renderView()

    expect(await screen.findByLabelText("Show collection count")).toBeTruthy()
  })

  it("sends draft values to the renderer and uses a sandboxed srcDoc preview", async () => {
    renderView()

    const frame = await screen.findByTitle("Live storefront preview")
    await waitFor(() => {
      expect(mockFetch.mock.calls.some(([path, options]) =>
        path === "/admin/appearance/preview" && options.method === "POST"
      )).toBe(true)
    })

    const previewCall = mockFetch.mock.calls.find(([path]) => path === "/admin/appearance/preview")
    expect(previewCall?.[1]).toMatchObject({
      method: "POST",
      body: {
        theme_id: "fixture-theme",
        values: {
          canvas: "#F5F2EA",
          radius_card: 12,
          "hero.subheading": "A section setting",
        },
      },
    })
    expect(frame.getAttribute("sandbox")).toBe("")
    await waitFor(() => {
      expect(frame.getAttribute("srcdoc")).toContain("Fixture theme preview")
    })
  })

  it("keeps an oversized inline image out of the preview and save document", async () => {
    renderView()
    const field = await screen.findByLabelText("Hero image")
    const file = new File([new Uint8Array(2 * 1024 * 1024)], "large.png", { type: "image/png" })
    fireEvent.change(field, { target: { files: [file] } })
    expect(await screen.findByText(/would exceed the 2 MB limit/)).toBeTruthy()
    expect(screen.queryByAltText("Hero image preview")).toBeNull()
  })

  it("keeps the last rendered preview when a later draft preview fails", async () => {
    renderView()

    const frame = await screen.findByTitle("Live storefront preview")
    await waitFor(() => {
      expect(frame.getAttribute("srcdoc")).toContain("Fixture theme preview")
    })
    previewFailure = true
    fireEvent.change(await screen.findByLabelText("Heading"), {
      target: { value: "Updated draft" },
    })

    expect(await screen.findByText(/showing the last available preview/i)).toBeTruthy()
    expect(frame.getAttribute("srcdoc")).toContain("Fixture theme preview")
  })

  it("ignores an older preview response after a newer draft has rendered", async () => {
    let resolveFirst: (value: { html: string }) => void = () => undefined
    previewReplies = [
      new Promise<{ html: string }>((resolve) => {
        resolveFirst = resolve
      }),
      Promise.resolve({
        html: "<!doctype html><html><body><h1>Latest preview</h1></body></html>",
      }),
    ]
    renderView()

    const frame = await screen.findByTitle("Live storefront preview")
    const previewCalls = () => mockFetch.mock.calls.filter(([path]) => path === "/admin/appearance/preview")
    await waitFor(() => expect(previewCalls()).toHaveLength(1))

    fireEvent.change(await screen.findByLabelText("Heading"), {
      target: { value: "Current draft" },
    })
    await waitFor(() => expect(previewCalls()).toHaveLength(2))
    await waitFor(() => expect(frame.getAttribute("srcdoc")).toContain("Latest preview"))

    resolveFirst({
      html: "<!doctype html><html><body><h1>Stale preview</h1></body></html>",
    })
    await waitFor(() => expect(frame.getAttribute("srcdoc")).toContain("Latest preview"))
    expect(frame.getAttribute("srcdoc")).not.toContain("Stale preview")
  })

  it("keeps the no-active-theme state empty until the merchant chooses one", async () => {
    appearance = { theme_id: null, values: {} }
    renderView()

    expect(await screen.findByText(/choose a theme to edit appearance/i)).toBeTruthy()
    expect(screen.queryByLabelText("Canvas color")).toBeNull()

    fireEvent.change(screen.getByLabelText("Theme"), { target: { value: "fixture-theme" } })

    expect(await screen.findByLabelText("Canvas color")).toBeTruthy()
  })

  it("keeps the draft visible and offers a retry when save is unavailable", async () => {
    putError = new Error("Appearance service unavailable")
    renderView()

    const heading = await screen.findByLabelText("Heading")
    fireEvent.change(heading, { target: { value: "Draft heading" } })
    fireEvent.click(screen.getByRole("button", { name: /save appearance/i }))

    expect(await screen.findByText(/changes are still here/i)).toBeTruthy()
    await waitFor(() => expect((screen.getByLabelText("Heading") as HTMLInputElement).value).toBe("Draft heading"))
  })
})
