import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import i18n from "i18next"
import { initReactI18next } from "react-i18next"
import { MemoryRouter } from "react-router-dom"
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest"

const { mockFetch } = vi.hoisted(() => ({ mockFetch: vi.fn() }))
vi.mock("../../../../lib/client", () => ({ sdk: { client: { fetch: mockFetch } } }))

import enTranslations from "../../../../i18n/translations/en.json"
import type { StorePage } from "../../../../hooks/api/store-pages"
import { StorePagesView } from "../store-pages-view"

let pages: StorePage[] = []
let listError: unknown = null
let createError: unknown = null
let updateError: unknown = null
let deleteError: unknown = null
let nextId = 1

const initialFixturePages = (): StorePage[] => [
  {
    id: "spage_01",
    handle: "about-us",
    title: "About Us",
    body: "<p>Our story</p>",
    published: true,
    created_at: "2026-10-01T10:00:00Z",
    updated_at: "2026-10-01T10:00:00Z",
  },
  {
    id: "spage_02",
    handle: "shipping-policy",
    title: "Shipping Policy",
    body: "<p>Ships within 2 days</p>",
    published: false,
    created_at: "2026-10-02T10:00:00Z",
    updated_at: "2026-10-02T10:00:00Z",
  },
]

const configureApi = () => {
  mockFetch.mockImplementation((path: string, options: { method?: string; body?: Record<string, unknown> } = {}) => {
    const method = options.method ?? "GET"

    if (path === "/admin/store-pages" && method === "GET") {
      if (listError) return Promise.reject(listError)
      return Promise.resolve({
        store_pages: [...pages],
        count: pages.length,
        offset: 0,
        limit: 50,
      })
    }

    if (path === "/admin/store-pages" && method === "POST") {
      if (createError) return Promise.reject(createError)
      const body = options.body ?? {}
      const created: StorePage = {
        id: `spage_new_${nextId++}`,
        handle: String(body.handle ?? ""),
        title: String(body.title ?? ""),
        body: String(body.body ?? ""),
        published: Boolean(body.published),
        created_at: "2026-10-03T10:00:00Z",
        updated_at: "2026-10-03T10:00:00Z",
      }
      pages = [...pages, created]
      return Promise.resolve({ store_page: created })
    }

    const itemMatch = path.match(/^\/admin\/store-pages\/([^/]+)$/)
    if (itemMatch && method === "POST") {
      if (updateError) return Promise.reject(updateError)
      const pageId = itemMatch[1]
      const body = options.body ?? {}
      const existing = pages.find((page) => page.id === pageId)
      if (!existing) {
        return Promise.reject(new Error(`Store page ${pageId} not found`))
      }
      const updated: StorePage = {
        ...existing,
        handle: body.handle !== undefined ? String(body.handle) : existing.handle,
        title: body.title !== undefined ? String(body.title) : existing.title,
        body: body.body !== undefined ? String(body.body) : existing.body,
        published: body.published !== undefined ? Boolean(body.published) : existing.published,
        updated_at: "2026-10-04T10:00:00Z",
      }
      pages = pages.map((page) => (page.id === pageId ? updated : page))
      return Promise.resolve({ store_page: updated })
    }

    if (itemMatch && method === "DELETE") {
      if (deleteError) return Promise.reject(deleteError)
      const pageId = itemMatch[1]
      pages = pages.filter((page) => page.id !== pageId)
      return Promise.resolve({
        id: pageId,
        object: "store_page",
        deleted: true,
      })
    }

    return Promise.reject(new Error(`Unexpected API request: ${method} ${path}`))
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
        <StorePagesView />
      </MemoryRouter>
    </QueryClientProvider>
  )
}

describe("Admin Store Pages", () => {
  beforeAll(async () => {
    if (!i18n.isInitialized) {
      await i18n.use(initReactI18next).init({
        lng: "en",
        fallbackLng: "en",
        resources: {
          en: {
            translation: enTranslations,
          },
        },
        interpolation: {
          escapeValue: false,
        },
      })
    }
  })

  beforeEach(() => {
    pages = initialFixturePages()
    listError = null
    createError = null
    updateError = null
    deleteError = null
    nextId = 1
    mockFetch.mockReset()
    configureApi()
  })

  afterEach(() => {
    cleanup()
  })

  it("lists store pages with handle, title, and published status badges", async () => {
    renderView()

    const aboutRow = await screen.findByTestId("store-page-row-spage_01")
    expect(within(aboutRow).getByText("About Us")).toBeTruthy()
    expect(within(aboutRow).getByText("/pages/about-us")).toBeTruthy()
    expect(within(aboutRow).getByText("Published")).toBeTruthy()

    const shippingRow = screen.getByTestId("store-page-row-spage_02")
    expect(within(shippingRow).getByText("Shipping Policy")).toBeTruthy()
    expect(within(shippingRow).getByText("/pages/shipping-policy")).toBeTruthy()
    expect(within(shippingRow).getByText("Draft")).toBeTruthy()
  })

  it("creates a new store page and adds it to the list", async () => {
    renderView()
    await screen.findByTestId("store-page-row-spage_01")

    fireEvent.change(screen.getByLabelText("Title"), { target: { value: "Privacy Policy" } })
    fireEvent.change(screen.getByLabelText("Handle"), { target: { value: "privacy-policy" } })
    fireEvent.change(screen.getByLabelText("Body"), { target: { value: "<p>We respect privacy.</p>" } })
    fireEvent.click(screen.getByLabelText("Published"))

    fireEvent.click(screen.getByRole("button", { name: "Create page" }))

    await waitFor(() => {
      expect(mockFetch).toHaveBeenCalledWith("/admin/store-pages", {
        method: "POST",
        body: {
          handle: "privacy-policy",
          title: "Privacy Policy",
          body: "<p>We respect privacy.</p>",
          published: true,
        },
      })
    })

    const newRow = await screen.findByTestId("store-page-row-spage_new_1")
    expect(within(newRow).getByText("Privacy Policy")).toBeTruthy()
    expect(within(newRow).getByText("/pages/privacy-policy")).toBeTruthy()
    expect(within(newRow).getByText("Published")).toBeTruthy()
  })

  it("edits an existing store page via the edit panel and supports cancel", async () => {
    renderView()
    const shippingRow = await screen.findByTestId("store-page-row-spage_02")

    fireEvent.click(within(shippingRow).getByRole("button", { name: "Edit" }))

    expect(screen.getByRole("heading", { name: "Edit page: Shipping Policy" })).toBeTruthy()
    const titleInput = screen.getByLabelText("Title") as HTMLInputElement
    const handleInput = screen.getByLabelText("Handle") as HTMLInputElement
    const bodyInput = screen.getByLabelText("Body") as HTMLTextAreaElement

    expect(titleInput.value).toBe("Shipping Policy")
    expect(handleInput.value).toBe("shipping-policy")
    expect(bodyInput.value).toBe("<p>Ships within 2 days</p>")

    fireEvent.change(titleInput, { target: { value: "Delivery & Shipping" } })
    fireEvent.change(bodyInput, { target: { value: "<p>Ships within 24 hours</p>" } })
    fireEvent.click(screen.getByRole("button", { name: "Save changes" }))

    await waitFor(() => {
      expect(mockFetch).toHaveBeenCalledWith("/admin/store-pages/spage_02", {
        method: "POST",
        body: {
          handle: "shipping-policy",
          title: "Delivery & Shipping",
          body: "<p>Ships within 24 hours</p>",
          published: false,
        },
      })
    })

    await waitFor(() => {
      expect(within(screen.getByTestId("store-page-row-spage_02")).getByText("Delivery & Shipping")).toBeTruthy()
    })
    expect(screen.getByRole("heading", { name: "Create page" })).toBeTruthy()

    // Cancel exits edit mode without issuing a mutation
    fireEvent.click(within(screen.getByTestId("store-page-row-spage_01")).getByRole("button", { name: "Edit" }))
    expect(screen.getByRole("heading", { name: "Edit page: About Us" })).toBeTruthy()
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }))
    expect(screen.getByRole("heading", { name: "Create page" })).toBeTruthy()
  })

  it("toggles published status for a store page", async () => {
    renderView()
    const shippingRow = await screen.findByTestId("store-page-row-spage_02")

    fireEvent.click(within(shippingRow).getByRole("button", { name: "Publish" }))

    await waitFor(() => {
      expect(mockFetch).toHaveBeenCalledWith("/admin/store-pages/spage_02", {
        method: "POST",
        body: { published: true },
      })
    })

    await waitFor(() => {
      expect(within(screen.getByTestId("store-page-row-spage_02")).getByText("Published")).toBeTruthy()
    })

    fireEvent.click(within(screen.getByTestId("store-page-row-spage_02")).getByRole("button", { name: "Unpublish" }))

    await waitFor(() => {
      expect(mockFetch).toHaveBeenCalledWith("/admin/store-pages/spage_02", {
        method: "POST",
        body: { published: false },
      })
    })

    await waitFor(() => {
      expect(within(screen.getByTestId("store-page-row-spage_02")).getByText("Draft")).toBeTruthy()
    })
  })

  it("deletes a store page after confirmation", async () => {
    renderView()
    const aboutRow = await screen.findByTestId("store-page-row-spage_01")

    fireEvent.click(within(aboutRow).getByRole("button", { name: "Delete" }))
    fireEvent.click(within(aboutRow).getByRole("button", { name: "Confirm delete" }))

    await waitFor(() => {
      expect(mockFetch).toHaveBeenCalledWith("/admin/store-pages/spage_01", {
        method: "DELETE",
      })
    })

    await waitFor(() => {
      expect(screen.queryByTestId("store-page-row-spage_01")).toBeNull()
    })
  })

  it("displays API validation errors next to the matching field and preserves input", async () => {
    createError = {
      type: "invalid_data",
      code: "invalid_store_page_handle",
      message: "handle must match ^[a-z0-9][a-z0-9-]{0,63}$",
    }

    renderView()
    await screen.findByTestId("store-page-row-spage_01")

    fireEvent.change(screen.getByLabelText("Title"), { target: { value: "FAQ" } })
    fireEvent.change(screen.getByLabelText("Handle"), { target: { value: "Invalid Handle!" } })
    fireEvent.click(screen.getByRole("button", { name: "Create page" }))

    const handleField = screen.getByTestId("store-page-field-handle")
    expect(
      await within(handleField).findByText("handle must match ^[a-z0-9][a-z0-9-]{0,63}$")
    ).toBeTruthy()
    expect((screen.getByLabelText("Title") as HTMLInputElement).value).toBe("FAQ")
    expect((screen.getByLabelText("Handle") as HTMLInputElement).value).toBe("Invalid Handle!")
  })

  it("shows an error alert and retry button when loading fails", async () => {
    listError = new Error("Store pages unavailable")
    renderView()

    expect(
      await screen.findByText("Could not load store pages. Try again when the service is available.")
    ).toBeTruthy()

    listError = null
    fireEvent.click(screen.getByRole("button", { name: "Retry loading" }))

    expect(await screen.findByTestId("store-page-row-spage_01")).toBeTruthy()
  })
})
