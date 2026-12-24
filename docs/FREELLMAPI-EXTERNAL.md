# External FreeLLMAPI provider (Saarthi Studio)

Saarthi Studio keeps three services separate. Changing the external provider
does not change the internal router or the JARVIS Host API.

| Service | Default port | Who owns it | Purpose |
|---|---:|---|---|
| Microsoft Store FreeLLMAPI (external) | 31415 on Windows/macOS desktop, 3001 self-hosted | The FreeLLMAPI desktop app or your own install | Optional external AI gateway |
| Saarthi internal FreeLLMAPI router | 3001 default (Studio-managed); Studio UI on 8765 | Saarthi Studio / Docker Compose | Built-in router used for chat, agent runs and the Router console |
| Saarthi Host API | 8766 | Saarthi Studio | JARVIS integration (auth, TLS, tokens, workspaces, projects, tasks, approvals, events) |

The external provider is a normal entry in the existing provider list with the
fixed id `freellmapi-external`. Its API key goes into the existing OS credential
store under `provider:freellmapi-external` (Windows Credential Manager, macOS
Keychain, or Linux Secret Service; the development/test mock backend is selected
with `FREE_AI_STUDIO_KEYCHAIN=mock`). The config file stores only the base URL,
model and enabled flag. No API key is written to config, logs or HTTP responses;
the status endpoints report only `has_key: true/false`.

## Supported installations and ports

| Installation | Documented default API port | Discovery source |
|---|---:|---|
| Windows desktop (Microsoft Store) | 31415 | `%APPDATA%\FreeLLMAPI\config.json` -> `port` (if present), then the controlled probe |
| macOS desktop | 31415 | `~/Library/Application Support/FreeLLMAPI/config.json` -> `port`, then the controlled probe |
| Linux desktop | 31415 | `~/.config/FreeLLMAPI/config.json` -> `port`, then the controlled probe |
| Windows self-hosted | 3001 | Manual base URL or the controlled probe |
| Linux self-hosted (Docker Compose) | 3001 | Manual base URL or the controlled probe |
| macOS self-hosted | 3001 | Manual base URL or the controlled probe |

The desktop app can pick a different port when 31415 is occupied, so its
`config.json` port is read first when it is available. The schema field used is
`port` (optional number); `lanAccess`, `theme` and `locale` are ignored. Saarthi
does not scan arbitrary ports. It checks only these sources in order:

1. An explicitly configured base URL (manual override in the card, or the saved
   `freellmapi-external` provider base URL).
2. The desktop `config.json` port.
3. A controlled runtime probe of the documented defaults (desktop 31415, then
   self-hosted 3001; the order is platform-aware).
4. Documented defaults as the fallback value shown in the UI.

Only `http://127.0.0.1`, `http://localhost`, `http://[::1]` (and HTTPS) URLs are
accepted. `/v1` is added once and never doubled. All discovery and basic status
checks use `GET /v1/models` only, so they do not consume inference quota.

## Configuration in the UI

Open **Settings -> Connection -> External FreeLLMAPI (Microsoft Store desktop)**.
The card is visually separate from the internal Router fields above it and from
the generic Providers list below it.

- **API base URL**: leave empty for auto-detection, or type an override such as
  `http://127.0.0.1:31415/v1` or `http://127.0.0.1:31416/v1`.
- **Detect service**: probes the configured source list and lists every
  candidate that answers. If more than one answers, pick one from the list and
  press **Use selected service**.
- **Unified API key**: paste the key from the external FreeLLMAPI app. It is
  sent only as `Authorization: Bearer <key>` and saved in the OS credential
  store. Leave the field blank on later saves to keep the saved key.
- **Save external settings**: saves URL, model and key under the fixed external
  provider id. Saving never writes the internal router settings.
- **Refresh models**: calls `GET /v1/models` and fills the model list; use
  `auto` or a returned model id.
- **Test connection**: runs the layered connection test below. Because it sends
  one minimal inference request (`max_tokens: 1`), it consumes a small amount of
  quota; the UI says so before running it.
- **Enable external provider / Disable external provider**: toggles the entry.
  Disabling falls back to the internal router and keeps the URL, model and key.
- **Use external FreeLLMAPI / Use internal router**: switches the active
  provider between the external gateway and the internal router. Switching does
  not stop, start or reconfigure the internal router.
- **Remove saved external key**: deletes the key from the credential store and
  keeps the URL and model.

Provider states shown in the card:

- **Connected**: GET /models, auth, model listing and inference all succeeded.
- **Connecting…**: a request is in progress.
- **Disconnected**: not configured or not tested yet.
- **Authentication failed**: missing key or HTTP 401/403.
- **Service unavailable**: no service answered or the server returned 5xx.
- **Model unavailable**: the selected model is absent from the list or was
  rejected during inference.

## Connection test stages

A basic status call or detection only does `GET /v1/models`. The full **Test
connection** checks and reports each stage:

1. Server reachable (TCP/HTTP response).
2. API authentication succeeds (`Authorization: Bearer <key>`).
3. Model listing works and the selected model (or `auto`) is available.
4. Minimal inference succeeds: `POST /v1/chat/completions` with
   `max_tokens: 1` and the selected model.
5. Errors are reported with the stage that failed; a TCP port being open never
   marks the provider connected.

The external client sends OpenAI-compatible requests through the existing
OpenAI-compatible provider pipeline. `/v1` is not appended twice. Anthropic
`/v1/messages` is not used by the existing Studio OpenAI-compatible client, so
it is not claimed as supported.

## Persistence

Settings live in the Studio config file and survive restart:
`active_provider = "freellmapi-external"` when selected, and the provider entry
holds the base URL, model and enabled flag. The key is restored from the OS
credential store. If the provider is disabled or removed, Studio falls back to
its internal router/default provider. The internal router lifecycle, Host API
port 8766, host authentication, TLS verification, tokens, workspace/project/task
handling, approvals and events are unchanged.

## Troubleshooting

- **No service responds**: start the Microsoft Store FreeLLMAPI app (or your
  self-hosted instance) and check that its API host/port matches the card. On
  Windows desktop the default is `127.0.0.1:31415`; self-hosted is 3001.
- **Authentication failed**: paste the unified API key from the external app
  into the key field and save again. Do not reuse keys from the documentation.
- **Multiple services detected**: choose the external service in the candidate
  list. Saarthi does not guess between two working gateways.
- **Wrong port**: read the port in the FreeLLMAPI desktop app or its
  `config.json`, then enter `http://127.0.0.1:<port>/v1` in the card and save.
- **Internal router affected**: it is not changed by this card. Use the Router
  view and the existing Router fields for the internal router. Check that
  active provider is set to internal router if you want Studio's built-in
  gateway to handle chat.
- **JARVIS link**: verify Saarthi's Host API still listens on 8766. The external
  provider selection does not alter host settings, tokens or TLS.
- **Cross-platform paths**: on macOS the desktop config is under
  `~/Library/Application Support/FreeLLMAPI/config.json`; on Linux it is under
  `~/.config/FreeLLMAPI/config.json`; on Windows it is under
  `%APPDATA%\FreeLLMAPI\config.json`. Go keychain tokens are stored by the OS
  credential store.

## Related files

- `app/src/ai/freellmapi.rs`: external provider backend, discovery, layered
  probes, key handling, handlers and tests.
- `app/src/ai/providers.rs`: named provider entries (adds `enabled`, preserved
  across edits; active selection skips disabled entries).
- `app/static/index.html`, `app/static/app.js`, `app/static/styles.css`: the
  separate card and its controls.
- `app/static/tests/external-freellmapi.test.js`: browser-free UI tests.
