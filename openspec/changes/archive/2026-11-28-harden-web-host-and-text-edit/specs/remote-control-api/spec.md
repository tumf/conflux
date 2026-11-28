## ADDED Requirements

### Requirement: TCP Host authority allow-list

Every `/api/v2` request received on the TCP listener MUST have its `Host` header validated before origin evaluation, preflight handling, credential-transport checks, and bearer authentication. The request MUST be accepted only when the host part of `Host`, compared case-insensitively and without regard to the port, is an IPv4 or IPv6 address literal, is exactly `localhost`, or is exactly the host of a configured exact allowed origin. A missing, malformed, or any other `Host` MUST be refused with HTTP 403 and `error_code` `forbidden`, carrying the request's `correlation_id`, without CORS grant headers and without reaching a handler. The rule MUST apply to every gated route, including reads, `POST /api/v2/commands`, the SSE stream, the WebSocket upgrade, preflight requests, and `/api/v2/health`. Requests received on the Unix domain socket MUST NOT be subject to this check. This requirement narrows "Exact-origin V2 CORS": direct same-origin is evaluated only for a request whose `Host` already passed this check.

#### Scenario: Rebound read without Origin is refused

- **GIVEN** a loopback TCP listener with no bearer token configured
- **WHEN** a client sends `GET /api/v2/state` with `Host: evil.example:8080` and no `Origin`
- **THEN** the response is 403 with `error_code` `forbidden` and a `correlation_id`
- **AND** no instance state is returned

#### Scenario: Rebound command with matching Origin is refused

- **GIVEN** a loopback TCP listener with no bearer token configured
- **WHEN** a client sends `POST /api/v2/commands` with `Host: evil.example:8080` and `Origin: http://evil.example:8080`
- **THEN** the response is 403 with `error_code` `forbidden` and no `Access-Control-Allow-Origin` header
- **AND** no command record is created and no command reaches the executor

#### Scenario: Stream upgrades, preflight, and health are refused

- **GIVEN** a TCP listener
- **WHEN** a client with `Host: evil.example:8080` requests `GET /api/v2/events`, a WebSocket upgrade on `/api/v2/ws`, an `OPTIONS` preflight, or `GET /api/v2/health`
- **THEN** each response is 403 with `error_code` `forbidden`
- **AND** no stream is established

#### Scenario: Host is refused before credentials are examined

- **GIVEN** a TCP listener with a bearer token configured
- **WHEN** a client sends a protected request with `Host: evil.example:8080`, with or without the valid token
- **THEN** the response is 403 `forbidden` rather than 401 `unauthorized`

#### Scenario: Missing Host is refused on TCP

- **GIVEN** a TCP listener
- **WHEN** a request arrives without a `Host` header
- **THEN** the response is 403 with `error_code` `forbidden`

#### Scenario: Loopback, LAN address, and allowed-origin hosts are served

- **GIVEN** a TCP listener whose configured exact allowed origins include `https://ops.example.com`
- **WHEN** clients send otherwise valid requests with `Host` `127.0.0.1:8080`, `[::1]:8080`, `localhost:8080`, `192.168.1.50:8080`, and `ops.example.com`
- **THEN** each request is processed by the existing origin, credential, and handler rules unchanged

#### Scenario: Unix socket ignores Host

- **GIVEN** the Unix domain socket listener
- **WHEN** a local client sends `GET /api/v2/state` with `Host: evil.example`
- **THEN** the request is served under the existing Unix socket policy

### Requirement: Remote text edit refuses Conflux configuration files

The remote text edit read routes and the `write_change_text` and `write_worktree_text` commands MUST refuse, with `text_not_editable` and reason `conflux_owned_path`, any path that has a component equal to the project configuration file name `.cflx.jsonc` under ASCII case-insensitive comparison, at any depth. The refusal MUST be decided lexically before any filesystem access, MUST apply identically on the Unix socket and the TCP listener, and MUST apply to both the change scope and the worktree scope. This requirement extends the `conflux_owned_path` reason of "Bounded remote text edit API"; no new reason token is introduced, and a file whose name merely contains that name remains ordinary text.

#### Scenario: Worktree-scope configuration write is refused

- **GIVEN** the main worktree contains `.cflx.jsonc`
- **WHEN** a client submits `write_worktree_text` with `params.path` `.cflx.jsonc` and either `expected` kind
- **THEN** the record fails with `text_not_editable` and reason `conflux_owned_path`
- **AND** the file bytes are unchanged

#### Scenario: Change-scope configuration write is refused

- **GIVEN** a tracked, non-archived change
- **WHEN** a client submits `write_change_text` with `params.path` `.cflx.jsonc`
- **THEN** the record fails with `text_not_editable` and reason `conflux_owned_path`
- **AND** no file is created or modified

#### Scenario: Case variants and nested configuration files are refused

- **GIVEN** either scope
- **WHEN** a client reads or writes `.CFLX.JSONC` or `sub/.cflx.jsonc`
- **THEN** the request is refused with `text_not_editable` and reason `conflux_owned_path`

#### Scenario: Configuration read is refused

- **GIVEN** the main worktree contains `.cflx.jsonc`
- **WHEN** a client requests `GET /api/v2/worktrees/{worktree_id}/text?path=.cflx.jsonc`
- **THEN** the read is refused as `text_not_editable` naming `conflux_owned_path` and no content is returned

#### Scenario: Similar names stay editable

- **GIVEN** a scope containing `.cflx.jsonc.bak` and `cflx.jsonc`
- **WHEN** a client addresses either file
- **THEN** no `conflux_owned_path` refusal is produced
