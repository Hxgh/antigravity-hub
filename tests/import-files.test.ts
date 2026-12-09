import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { afterEach, expect, it, vi } from "vitest";
import { applyImport, pickAndReadJsonFiles, previewImport } from "../src/client/api";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

const sources = [
  JSON.stringify({ type: "antigravity", email: "first@example.com" }),
  JSON.stringify({ format: "cockpit", accounts: [{ email: "second@example.com" }] }),
] as const;

afterEach(() => vi.unstubAllGlobals());

it("preserves each chosen desktop file and previews them in one request", async () => {
  vi.stubGlobal("window", { __TAURI_INTERNALS__: {} });
  vi.mocked(open).mockResolvedValueOnce(["first.json", "second.json"]);
  vi.mocked(invoke).mockResolvedValueOnce(sources[0]).mockResolvedValueOnce(sources[1]);
  const files = await pickAndReadJsonFiles();

  expect(open).toHaveBeenCalledWith(expect.objectContaining({ multiple: true }));
  expect(files.map((file) => file.name)).toEqual(["first.json", "second.json"]);
  await previewImport(files.map((file) => file.content), null, "skip");
  expect(invoke).toHaveBeenLastCalledWith("preview_import", {
    rawJsonFiles: sources,
    explicitFormat: null,
    strategy: "skip",
  });
});

it("sends selected files together while keeping pasted JSON compatible", async () => {
  const fetch = vi.fn().mockImplementation(async () => Response.json({}));
  vi.stubGlobal("fetch", fetch);

  await applyImport(sources, null, "skip");
  await applyImport(sources[0], null, "merge");

  expect(fetch).toHaveBeenNthCalledWith(
    1,
    "/api/import/apply",
    expect.objectContaining({
      body: JSON.stringify({ rawJsonFiles: sources, explicitFormat: null, strategy: "skip" }),
    })
  );
  expect(fetch).toHaveBeenNthCalledWith(
    2,
    "/api/import/apply",
    expect.objectContaining({
      body: JSON.stringify({ rawJson: sources[0], explicitFormat: null, strategy: "merge" }),
    })
  );
});
