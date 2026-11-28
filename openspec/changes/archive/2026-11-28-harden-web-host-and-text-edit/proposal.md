---
change_type: implementation
priority: high
dependencies: []
references:
  - openspec/CONSTITUTION.md
  - openspec/specs/remote-control-api/spec.md
  - src/web/remote_control_api/auth.rs
  - src/web/remote_control_api/mod.rs
  - src/web/remote_control_api/text_edit.rs
  - src/web/mod.rs
  - src/config/load.rs
  - docs/guides/USAGE.md
  - docs/guides/WEBUI.md
verifications:
  - id: web-hardening-tests
    requirement: A TCP /api/v2 request with a non-allow-listed Host is refused before origin and credential evaluation, the Unix socket is unaffected, and remote text edit refuses Conflux configuration files in both scopes.
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: src/web/remote_control_api/tests/auth_tests.rs
    evidence: "cargo test --lib web:: exits zero and its output lists the new tcp_host_ and remote_text_edit_refuses_conflux_configuration tests as passed."
    rerun: "cargo test --lib web::"
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
  - id: host-rule-docs
    requirement: The operator documentation states the TCP Host rule and the configuration-file text-edit refusal.
    phase: pre-integration
    owner: conflux-acceptance
    trigger: pull-request-validation
    automation: docs/guides/WEBUI.md
    evidence: The command prints at least one matching line from each of the three named files.
    rerun: 'grep -n -i "dns rebinding" docs/guides/WEBUI.md docs/guides/USAGE.md AGENTS.md'
    prerequisites: []
    execution_class: repository-local
    completion_role: change-blocking
---

# Refuse foreign Host authorities on TCP and Conflux configuration files in remote text edit

**Change Type**: implementation

## Why

Two verified defects let a web page the operator merely visits drive a token-free loopback `cflx --web`.

**(a) DNS rebinding passes the origin gate.** `check_origin` (`src/web/remote_control_api/auth.rs:176-212`) treats a request as same-origin when its `Origin` equals `direct_origin(headers)`, and `direct_origin` (`auth.rs:216-221`) is built from the request's own `Host` header. Nothing validates `Host`. A loopback bind may run without a token: `WebConfig::validate` (`src/web/mod.rs:160-192`) only demands one for a non-loopback bind, and `check_bearer` (`auth.rs:117-120`) returns `Ok` when no token is configured. A page at `http://evil.example:PORT` whose DNS is rebound to `127.0.0.1` therefore sends `Host: evil.example:PORT` and `Origin: http://evil.example:PORT`, passes the gate (`src/web/remote_control_api/mod.rs:783-815`), and can `POST /api/v2/commands` (start, force-stop, worktree delete and merge, text writes) and read state, logs, and text. Its same-origin `GET`s carry no `Origin` at all, so they return `Ok(None)` at `auth.rs:181-186` without any comparison.

**(b) Remote text edit can write the file the owner executes.** `lexical_refusal` (`src/web/remote_control_api/text_edit.rs:190-201`) refuses only `.git` components, top-level `.wt/`, and top-level `.conflux-inflight`. The worktree scope root is the registered worktree directory (`text_edit.rs:904-909`, `src/web/remote_control_api/worktrees.rs:1288-1290`), which includes the main worktree. `write_worktree_text` therefore accepts `.cflx.jsonc` — the project configuration (`PROJECT_CONFIG_FILE`, `src/config/defaults.rs:6`, loaded from the working directory at `src/config/load.rs:127-132`) that holds the shell commands and hooks the owner runs. That is argv registration over TCP, which `AGENTS.md` ("Local API socket") reserves for the Unix socket.

## What Changes

### 1. Host allow-list on the TCP listener

Add one check to `gate` in `src/web/remote_control_api/mod.rs`, placed immediately after `resolve_correlation_id` (needed for the error body) and before `check_origin`, the preflight short-circuit, the out-of-band credential check, and `check_bearer`. It runs only when the request carries the `ApiTransport::Tcp` extension, which the TCP listener attaches at `src/web/mod.rs:532`; the Unix listener attaches `ApiTransport::Unix` at `src/web/mod.rs:491` and is not checked. Implement the decision as one method `RemoteControlAuth::check_host(&self, headers, correlation_id) -> Result<(), ApiError>` in `auth.rs`, beside `check_origin`.

The rule, stated completely:

1. Read the `Host` header. Parse it with the existing `normalize_origin(&format!("http://{host}"))` (`auth.rs:42-76`), which lowercases the host and strips IPv6 brackets. A missing, non-UTF-8, or unparsable `Host` is refused.
2. The request is accepted when the parsed host is any one of:
   - an IP address literal — it parses as `std::net::IpAddr` (any IPv4 or IPv6 address, loopback or not);
   - exactly `localhost`;
   - exactly the host of a configured `--web-allowed-origin` (`RemoteControlAuth.allowed_origins`, already lowercased).
3. The port is never compared.
4. Anything else is refused with the existing forbidden shape: HTTP 403, `error_code: "forbidden"`, the request's `correlation_id`, and the message `host is not allowed for /api/v2; address the listener by IP address or localhost, or configure --web-allowed-origin`. The refusal carries no CORS headers and reaches no handler.

The check covers every route under the gate: all `/api/v2` reads, `POST /api/v2/commands`, the SSE stream `/api/v2/events`, the WebSocket upgrade `/api/v2/ws`, `OPTIONS` preflights, the unauthenticated `/api/v2/health`, and the OpenAPI/Swagger routes.

Why this exact rule:

- **Any IP literal, not only loopback.** `--web-bind` must itself be an IP literal (it is parsed as a `SocketAddr` at `src/web/mod.rs:512`), and a `0.0.0.0` bind publishes a LAN-IP URL through `build_access_url` (`src/web/url.rs:35-45`), so a phone following the QR code sends `Host: 192.168.x.y:PORT`. DNS rebinding needs a *name* the attacker controls; a browser whose page origin is an IP literal connects to that address and nowhere else, so an IP-literal `Host` cannot be a rebound request. Accepting every IP literal keeps LAN access by any interface address working without enumerating interfaces.
- **No port comparison.** A rebound request necessarily arrives on the listener's own port, so comparing it rejects nothing an attacker sends, while a reverse proxy that preserves the external `Host` presents `ops.example.com` with the proxy's port or none.
- **Allowed-origin hosts.** `--web-allowed-origin` is already the operator's declaration of the external name a proxy serves (`docs/guides/USAGE.md:216-219`); reusing it needs no new flag.

`check_origin` and `direct_origin` are unchanged: once `Host` is constrained to the set above, the existing same-origin comparison is safe.

### 2. Conflux configuration files are a Conflux-owned path

Extend `lexical_refusal` (`text_edit.rs:190-201`): a path with **any component** that equals `.cflx.jsonc` ASCII-case-insensitively (`crate::config::defaults::PROJECT_CONFIG_FILE`, compared with `eq_ignore_ascii_case` as the `.git` rule already does) returns `NotEditable::ConfluxOwnedPath`. No new reason token is introduced.

- **All transports, reads and writes, both scopes.** The refusal lives in the one lexical function both `GET .../text` and `write_change_text` / `write_worktree_text` already pass through (`text_edit.rs:336-341`), so it applies identically on the Unix socket and on TCP. A UDS client already has filesystem access as the same user and loses nothing; a transport-dependent branch would add a code path for no gained capability. Reads are refused with writes because the walk is shared and the configuration can embed command lines the operator did not mean to publish over TCP.
- **Any depth, case-insensitive.** `.cflx.jsonc` is the only project-local file name the loader reads (`src/config/load.rs:127`); the global `cflx/config.jsonc` candidates live outside every scope root. Matching at any depth keeps one rule for both scopes and covers a nested project directory; case-insensitive matching covers case-insensitive filesystems, where `.CFLX.jsonc` opens the same file.

### 3. Documentation

- `docs/guides/USAGE.md`: in the client-author note on cross-origin access (~line 216) add the TCP Host rule and name DNS rebinding as what it prevents; in the "Excluded paths" bullet (~line 703) add `.cflx.jsonc` at any depth, case-insensitive, under `conflux_owned_path`.
- `docs/guides/WEBUI.md`: after the non-loopback bind paragraph (~line 97-104) state the Host rule, that a name other than `localhost` needs `--web-allowed-origin`, and that the Unix socket is unaffected.
- `AGENTS.md` "Local API socket": one bullet stating the TCP Host rule and that remote text edit refuses `.cflx.jsonc`.
- `src/web/remote_control_api/dto.rs`: no schema change. `forbidden` and `conflux_owned_path` are existing tokens, so the generated OpenAPI document and `tests/openapi_contract_tests.rs` need no edit.

## Preserved Contracts

- Unix-socket requests are served regardless of `Host`.
- Token-free loopback access by `http://localhost:PORT`, `http://127.0.0.1:PORT`, and `http://[::1]:PORT` keeps working, as does token-authenticated LAN access by IP.
- Origin evaluation, CORS headers, bearer enforcement, and credential-transport refusals are unchanged for accepted hosts.
- A router with no transport extension (in-process test routers) is not Host-checked; existing tests need no change.
- Existing `text_not_editable` reasons and every other text-edit rule are unchanged; `sub/.conflux-inflight` stays ordinary text.
- No new configuration key, CLI flag, error code, refusal reason, or abstraction.

## Acceptance Criteria

- A TCP request with `Host: evil.example:PORT` is answered 403 `forbidden` for `GET /api/v2/state` without `Origin`, for `POST /api/v2/commands` with `Origin: http://evil.example:PORT` (no command record is created), for `GET /api/v2/events`, for a `GET /api/v2/ws` upgrade, for an `OPTIONS` preflight, and for `GET /api/v2/health`.
- A TCP request with a missing `Host` is answered 403 `forbidden`.
- TCP requests with `Host` `127.0.0.1:PORT`, `[::1]:PORT`, `localhost:PORT`, `LOCALHOST:PORT`, `192.168.1.50:PORT`, and — with `--web-allowed-origin https://ops.example.com` — `ops.example.com` are processed exactly as before.
- With a token configured, a foreign `Host` is refused with 403 `forbidden`, not 401, with or without a valid token.
- A Unix-socket request with `Host: evil.example` is served.
- `GET .../text`, `write_change_text`, and `write_worktree_text` addressing `.cflx.jsonc`, `.CFLX.JSONC`, or `sub/.cflx.jsonc` are refused with `text_not_editable` and reason `conflux_owned_path`; no bytes change. `.cflx.jsonc.bak` and `cflx.jsonc` remain ordinary text.

## Explicit Completion Conditions

- `RemoteControlAuth::check_host` exists in `src/web/remote_control_api/auth.rs` and `gate` in `src/web/remote_control_api/mod.rs` calls it for `ApiTransport::Tcp` requests before `check_origin`.
- `lexical_refusal` in `src/web/remote_control_api/text_edit.rs` returns `ConfluxOwnedPath` for a `PROJECT_CONFIG_FILE` component.
- The tests named in `tasks.md` exist and `cargo test --lib web::` exits zero. Each new test runs in under one second or carries the heavy marker required by `AGENTS.md` "Unit Tests"; none asserts on wall-clock time.
- `docs/guides/USAGE.md`, `docs/guides/WEBUI.md`, and `AGENTS.md` state the rule; the `host-rule-docs` command prints a line from each.

## Rejected Alternatives

- **Accept only loopback literals plus the configured bind address.** A `0.0.0.0` bind is reachable on every interface address and `build_access_url` knows only one of them; this would break LAN access by any other address, or need interface enumeration, without rejecting any rebound request the chosen rule accepts.
- **Compare the port with the listener port.** Rejects no rebound request and breaks reverse proxies that preserve the external `Host`.
- **Require a token on loopback.** Changes the documented token-free local policy and every local client; out of proportion to the defect.
- **Refuse configuration writes on TCP only.** Adds a transport branch inside text edit to preserve a capability a UDS client already has through the filesystem.
- **Check `Host` when the transport marker is absent as well.** Every in-process test router would need a `Host` header for no production effect: both production listeners are tagged at `src/web/mod.rs:491` and `:532`.

## Out of Scope

- **A general executable-file denylist** (`Makefile`, `AGENTS.md`, `.wt/`-like project scripts, CI files). The Host check closes the unauthenticated path; token-authenticated editing of project files is the purpose of remote text edit, and a name denylist can never be complete.
- **A configuration file named by `--config PATH`** (`src/cli.rs:67`) that the operator places inside a worktree under another name. Its name is arbitrary and is not known to the text-edit layer; covering it needs new plumbing.
- **The embedded static assets** `/`, `/style.css`, `/app.js` (`src/web/mod.rs:238-240`). They are compile-time constants with no instance state and are outside the v2 gate.
- **Mandatory tokens, TLS, or changes to `--web-allowed-origin` syntax.**
- **Translated README/QUICKSTART files.**
- Repository-wide `cargo fmt` and `clippy` are run by the tracked `.pre-commit-config.yaml` hooks for Rust changes and get no task of their own.

## Assumptions

- Browsers never send an attacker-chosen IP-literal `Host` to a different address, so IP literals are not a rebinding vector.
- The TCP listener serves HTTP/1.1 only (`axum` is built with `ws` and default features, `Cargo.toml:81`), so `Host` is the authority; no `:authority` fallback is specified.
- An operator who reaches the TCP listener through a custom DNS name (for example an `/etc/hosts` alias) and has not declared it with `--web-allowed-origin` will now get 403 and must declare it. This is the intended, documented behavior change.
