import * as fs from "node:fs";
import * as path from "node:path";
import { randomUUID } from "node:crypto";

export interface StoredProvider {
  id: string;
  name: string;
  base_url: string;
  api_key: string;
  model: string;
  created_at: number;
  updated_at: number;
  last_test?: {
    ok: boolean;
    message: string;
    latency_ms: number;
    checked_at: number;
  };
}

export interface ProviderSummary {
  id: string;
  name: string;
  base_url: string;
  model: string;
  has_key: boolean;
  active: boolean;
  created_at: number;
  updated_at: number;
  last_test?: StoredProvider["last_test"];
}

interface ProviderFileShape {
  active: string;
  providers: StoredProvider[];
}

function normalizeUrl(raw: string): string {
  const trimmed = String(raw || "").trim().replace(/\/+$/, "");
  if (!trimmed) return "";
  return trimmed.endsWith("/v1") ? trimmed : `${trimmed}/v1`;
}

export class ProviderStore {
  private data: ProviderFileShape = { active: "default", providers: [] };

  constructor(private readonly file: string) {
    this.load();
  }

  private load(): void {
    try {
      const raw = JSON.parse(fs.readFileSync(this.file, "utf8")) as Partial<ProviderFileShape>;
      this.data = {
        active: typeof raw.active === "string" && raw.active ? raw.active : "default",
        providers: Array.isArray(raw.providers) ? raw.providers : [],
      };
    } catch {
      this.data = { active: "default", providers: [] };
    }
  }

  private save(): void {
    fs.mkdirSync(path.dirname(this.file), { recursive: true, mode: 0o700 });
    const temp = `${this.file}.tmp`;
    fs.writeFileSync(temp, JSON.stringify(this.data, null, 2), { mode: 0o600 });
    fs.renameSync(temp, this.file);
  }

  list(): { providers: ProviderSummary[]; active: string } {
    const active = this.data.active || "default";
    return {
      active,
      providers: this.data.providers.map((entry) => ({
        id: entry.id,
        name: entry.name,
        base_url: entry.base_url,
        model: entry.model,
        has_key: Boolean(entry.api_key),
        active: entry.id === active,
        created_at: entry.created_at,
        updated_at: entry.updated_at,
        last_test: entry.last_test,
      })),
    };
  }

  rawList(): StoredProvider[] {
    return [...this.data.providers];
  }

  get(id: string): StoredProvider | null {
    return this.data.providers.find((entry) => entry.id === id) || null;
  }

  create(input: { name?: string; base_url?: string; api_key?: string; model?: string }): ProviderSummary {
    const name = String(input.name || "").trim().slice(0, 80);
    const base_url = normalizeUrl(String(input.base_url || ""));
    if (!name || !base_url) {
      throw new Error("A provider needs a name and base URL.");
    }
    const now = Date.now() / 1000;
    const provider: StoredProvider = {
      id: randomUUID(),
      name,
      base_url,
      api_key: String(input.api_key || "").trim(),
      model: String(input.model || "").trim() || "auto",
      created_at: now,
      updated_at: now,
    };
    this.data.providers.push(provider);
    this.save();
    return {
      id: provider.id,
      name: provider.name,
      base_url: provider.base_url,
      model: provider.model,
      has_key: Boolean(provider.api_key),
      active: this.data.active === provider.id,
      created_at: provider.created_at,
      updated_at: provider.updated_at,
    };
  }

  update(id: string, input: { name?: string; base_url?: string; api_key?: string; model?: string }): ProviderSummary | null {
    const provider = this.data.providers.find((entry) => entry.id === id);
    if (!provider) return null;
    if (typeof input.name === "string" && input.name.trim()) provider.name = input.name.trim().slice(0, 80);
    if (typeof input.base_url === "string" && input.base_url.trim()) provider.base_url = normalizeUrl(input.base_url);
    if (typeof input.api_key === "string" && input.api_key.trim()) provider.api_key = input.api_key.trim();
    if (typeof input.model === "string") provider.model = input.model.trim() || "auto";
    provider.updated_at = Date.now() / 1000;
    this.save();
    return {
      id: provider.id,
      name: provider.name,
      base_url: provider.base_url,
      model: provider.model,
      has_key: Boolean(provider.api_key),
      active: this.data.active === provider.id,
      created_at: provider.created_at,
      updated_at: provider.updated_at,
      last_test: provider.last_test,
    };
  }

  activate(id: string): StoredProvider | null {
    const provider = this.data.providers.find((entry) => entry.id === id);
    if (!provider) return null;
    this.data.active = id;
    this.save();
    return provider;
  }

  remove(id: string): boolean {
    const before = this.data.providers.length;
    this.data.providers = this.data.providers.filter((entry) => entry.id !== id);
    if (this.data.providers.length === before) return false;
    if (this.data.active === id) this.data.active = "default";
    this.save();
    return true;
  }

  async test(id: string, fetchImpl: typeof fetch): Promise<{ ok: boolean; message: string; latency_ms: number }> {
    const provider = this.get(id);
    if (!provider) throw new Error("Provider not found.");
    const started = Date.now();
    try {
      const headers: Record<string, string> = {};
      if (provider.api_key) headers.Authorization = `Bearer ${provider.api_key}`;
      const res = await fetchImpl(`${provider.base_url}/models`, {
        headers,
        signal: AbortSignal.timeout(8000),
      });
      const latency_ms = Date.now() - started;
      const ok = res.ok;
      const message = ok
        ? `${provider.name} answered (${res.status}) in ${latency_ms} ms.`
        : `${provider.name} returned HTTP ${res.status}.`;
      provider.last_test = { ok, message, latency_ms, checked_at: Date.now() / 1000 };
      this.save();
      return { ok, message, latency_ms };
    } catch (error) {
      const latency_ms = Date.now() - started;
      const message = `${provider.name} unreachable: ${(error as Error).message}`;
      provider.last_test = { ok: false, message, latency_ms, checked_at: Date.now() / 1000 };
      this.save();
      return { ok: false, message, latency_ms };
    }
  }
}
