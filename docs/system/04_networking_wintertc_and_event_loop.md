# Networking, WinterTC Web Platform & Async Event Loop Architecture

This document details Slice's multi-worker HTTP/1.1 & HTTP/2 server (`slice serve` in [`crates/slice-cli/src/server/mod.rs`](../../crates/slice-cli/src/server/mod.rs)), 3-level asynchronous concurrency model, outbound HTTPS/TLS 1.3 & HTTP/2 client ([`outbound_http/`](../../crates/slice-engine/src/net/outbound_http/mod.rs), [`http2/`](../../crates/slice-engine/src/net/http2/mod.rs)), deterministic time-travel event loop ([`event_loop/`](../../crates/slice-engine/src/runtime/event_loop/mod.rs)), RFC 6455 WebSocket engine ([`websocket/`](../../crates/slice-engine/src/net/websocket/mod.rs)), raw TCP/TLS/UDP sockets ([`sockets/`](../../crates/slice-engine/src/net/sockets/mod.rs)), and WinterTC + Node Core Tier-1 API surface.

---

## 1. Multi-Tenant `slice serve` & 3-Level Asynchronous Concurrency Architecture

```
+---------------------------------------------------------------------------------------------------+
|                               SliceVM 3-Level Concurrency Architecture                            |
|                                                                                                   |
|  Level 1: Multi-Worker Shared-Nothing HTTP Server (`slice serve --workers=N`)                     |
|  +-----------------------------+  +-----------------------------+  +---------------------------+  |
|  | Worker Thread #0            |  | Worker Thread #1            |  | Worker Thread #N-1        |  |
|  | - Pre-allocated 64KB/4KB    |  | - Pre-allocated 64KB/4KB    |  | - Pre-allocated 64KB/4KB  |  |
|  | - WarmBoaRealm (__slice_rc) |  | - WarmBoaRealm (__slice_rc) |  | - WarmBoaRealm            |  |
|  | - In-place reset_for_request|  | - In-place reset_for_request|  | - In-place reset          |  |
|  +--------------+--------------+  +--------------+--------------+  +-------------+-------------+  |
|                 |                                |                               |                |
|  Level 2: Per-Isolate Deterministic Event Loop (`crates/slice-engine/src/runtime/event_loop/`)    |
|  +--------------+--------------------------------+-------------------------------+-------------+  |
|  | - Zero-Cost Sync Fast-Path (`ACTIVE_ASYNC_ITEMS == 0` -> 0.00 ns scheduler overhead)        |  |
|  | - Priority Queue: Sync -> `process.nextTick` -> `Promise.then`/`queueMicrotask`             |  |
|  |                        -> `setImmediate` -> `setTimeout`/`setInterval` Slab Timer Wheel     |  |
|  | - Virtual Time-Warp (`--deterministic` / `slice test` warps timer deadlines in 0 ns)        |  |
|  +--------------+--------------------------------+-------------------------------+-------------+  |
|                 |                                                                                 |
|  Level 3: Background I/O & Compute Fan-Out Pools                                                  |
|  +--------------+-----------------------------------------+------------------------------------+  |
|  | - `Promise.all([fetch(...)])` Multiplexer -> `SHARED_OUTBOUND_CONN_POOL` (TLS 1.3 KeepAlive)|  |
|  | - `IDLE_WORKER_POOL` (`workers/`)         -> Attenuated MicroVM `Worker` / `worker_threads` |  |
|  +---------------------------------------------------------------------------------------------+  |
+---------------------------------------------------------------------------------------------------+
```

- **Zero-Allocation Stack HTTP/1.1 Parser, HTTP/2 (`h2`/`h2c`), & Vectorized Pipelined Flushing ([`server/mod.rs`](../../crates/slice-cli/src/server/mod.rs), [`serve_connection_keep_alive`](../../crates/slice-cli/src/server/connection/mod.rs), & [`h2.rs`](../../crates/slice-cli/src/server/connection/h2.rs)):**
  - Each worker thread in the `--workers=N` shared-nothing pool pre-allocates a reusable `64 KB` socket read buffer (`read_buf`) and `4 KB` write buffer (`write_buf`).
  - Incoming HTTP/1.1 requests are scanned incrementally via [`find_http_header_end_from`](../../crates/slice-cli/src/server/connection/mod.rs) (`LazyLock<memmem::Finder>`) with zero heap `String` allocations, extracting up to 16 headers into a stack-allocated `[(&str, &str); 16]` array (`headers_stack`), while inbound `Content-Length` (`<= 64 KiB` stack slice or `> 64 KiB` heap buffer) and `Transfer-Encoding: chunked` (`ChunkedBodyDecoder`) payloads pass raw `&[u8]` directly into [`HttpRequestContext::body_bytes`](../../crates/slice-engine/src/isolate/http_and_ws.rs) (`__slice_http_body_bytes`) with zero UTF-8 coercion or binary corruption.
  - Non-pipelined and large static assets stream directly from the zero-copy `mmap` payload slice without copying into `write_buf`, while pipelined HTTP/1.1 requests (`has_more_pipelined`) coalesce into `write_buf` (with automatic `shrink_to(16 KB)` after spikes above `64 KB`).
- **In-Place Isolate Reset ([`SliceIsolate::reset_for_request`](../../crates/slice-engine/src/isolate/mod.rs)) & Direct `JsObject::call`:**
  - Each worker resets its `SliceIsolate` in place, rebinding its `HardwareProtectionDomain` (`WRPKRU` register switch on PKU-capable Linux `x86_64`) and resetting CPU fuel and memory counters in nanoseconds.
  - On warm `SLICEBC\x01`/`SLICEBOA` hits, [`WarmBoaRealm::loaded_bundles`](../../crates/slice-engine/src/runtime/boa_realm/mod.rs) stores the compiled `boa_engine::JsObject` entrypoint function handle and invokes `fn_obj.call(...)` directly in Rust, completely bypassing JS source lexing and `ctx.eval`.
- **WinterTC Request/Response, Static Assets (`ETag`), `Response.sse`, & Post-Response `Slice.waitUntil(fn)`:**
  - Supports both `export default { async fetch(request, env, ctx) }` and `Slice.request()` / `Slice.respond(...)`.
  - In-memory static asset table serves `304 Not Modified` `BLAKE3` `ETag` hits in `< 2 us`.
  - Deferred `ctx.waitUntil` / `Slice.waitUntil` callbacks are drained via [`drain_wait_until_tasks`](../../crates/slice-engine/src/isolate/http_and_ws.rs) **after** the HTTP response bytes have been flushed to the client socket, while still charging CPU fuel to the tenant's compartment budget.

---

## 2. Outbound HTTP/1.1, HTTP/2 & HTTPS TLS 1.3 (`outbound_http/` & `http2/`)

- **Zero-Cost Lazy TLS 1.3 Engine ([`get_tls_client_config`](../../crates/slice-engine/src/net/outbound_http/mod.rs)):** Uses `rustls` (`v0.23`, `ring` crypto provider) and Mozilla's `webpki-roots` wrapped in a `OnceLock<Arc<rustls::ClientConfig>>` with 256-session in-memory TLS 1.3 session ticket resumption, plus a BLAKE3-keyed custom-CA `rustls::ClientConfig` cache (`CUSTOM_TLS_CLIENT_CONFIGS`) for `--ca-cert` / `NODE_EXTRA_CA_CERTS`. Pure-compute and HTTP workloads pay `0 bytes` of TLS root-store memory and `0.00 ns` cold-start overhead.
- **Keep-Alive Connection Pool (`OUTBOUND_CONN_POOL` & `SHARED_OUTBOUND_CONN_POOL`), Lock-Free 64 KB Thread-Local Read Staging (`FETCH_READ_BUF`), & O(N) HTTP/1.1 Framing ([`perform_single_hop_fetch`](../../crates/slice-engine/src/net/outbound_http/mod.rs)):** Caches warm TCP or TLS 1.3 connections partitioned by `(tenant_id, proxy_key, is_https, allow_private_networks, host_port)` (`30s` idle eviction), stages socket reads through lock-free bounded `FetchSlabSlotGuard` slots and thread-local `64 KB` buffers, skips interim `1xx` informational headers (`100 Continue`, `103 Early Hints`), and frames raw binary `Vec<u8>` bodies in linear $O(N)$ time via `Content-Length` in-place reuse or incremental `ChunkedBodyDecoder` without waiting for TCP EOF, while enforcing `MAX_OUTBOUND_HEADER_BYTES` (`64 KB`), `MAX_OUTBOUND_BODY_BYTES` (`16 MB`), and RFC 9110 `tchar`/CRLF header validation.
- **Zero-Trust Hop-by-Hop Redirect Guard ([`execute_outbound_fetch_with_redirects`](../../crates/slice-engine/src/net/outbound_http/mod.rs)):** Re-evaluates OCap host allowlist, Pre-Connect DNS Resolved-IP SSRF, and Egress DLP on every `301`/`302`/`303`/`307`/`308` redirect hop (up to 5 hops), automatically strips `Authorization`, `Cookie`, and `Proxy-Authorization` headers on cross-origin redirects, and supports `redirect: "follow" | "manual" | "error"`, `res.redirected`, and `res.url`.

---

## 3. Deterministic Time-Travel Event Loop (`event_loop/`)

- **Zero-Cost Synchronous Fast-Path (`ACTIVE_ASYNC_ITEMS`):** Synchronous scripts and synchronous HTTP handlers bypass the event loop scheduler completely (`0.00 ns` overhead, `4.0 KB` per-tenant compartment footprint).
- **Slab Timer Wheel, `setImmediate`, & Speculative On-Demand `Promise.prototype.then` Microtask Priority Hierarchy:**
  - Enforces strict Node.js / WinterTC priority ordering (`sync -> process.nextTick -> Promise.then / queueMicrotask -> setImmediate -> setTimeout(0)`), fires macrotask timers in deterministic `(deadline_ms, !is_immediate, id)` order with live cancellation/deadline re-verification before each callback, drains `nextTick` and microtasks after every macrotask turn, and enforces `MAX_ACTIVE_TIMERS = 1024` and `MAX_EVENT_LOOP_TICKS = 4096` (`SandboxViolation::CpuFuelExhausted`).
  - By default, `Promise.prototype.then` remains bound directly to `Boa`'s native Rust implementation (`__origThen`) with zero JS closure allocation overhead per `await` / `.then()`, and is only wrapped via `__slice_set_next_tick_hook(true)` when a script references or invokes `process.nextTick`.
- **Virtual Time-Warp (`virtual_time_warped_ms`):** When `BOA_DET_STATE` is active (`--deterministic` or `slice test`) and no live network sockets are in flight, the event loop warps the deterministic clock directly to the next timer's `deadline_ms` in **`0 ns`** without calling `std::thread::sleep`, executing 66-second exponential backoff test suites in `< 50 ms`.
- **Concurrent `Promise.all([fetch(...), ...])` Fan-Out via Bounded `FetchReactorPool` (`MAX_FETCH_REACTOR_WORKERS = 16`) & `AbortSignal.timeout(ms)`:** Executes single un-raced `fetch()` calls inline on the isolate thread, and dispatches concurrent `Promise.all([fetch(...), ...])` batches onto a lazily-initialized, bounded `FetchReactorPool` (`OnceLock<Arc<FetchReactorPool>>`, up to 16 reusable worker threads sharing `SHARED_OUTBOUND_CONN_POOL` and `slice-io::RegisteredBufferPool` 64 KB slabs) while racing timer deadlines (`AbortController`, `AbortSignal.abort()`, `AbortSignal.timeout(ms)`).

---

## 4. RFC 6455 WebSocket Engine (`websocket/`) & 5-Ring Raw TCP/TLS/UDP Sockets (`sockets/`)

- **RFC 6455 WebSockets ([`crates/slice-engine/src/net/websocket/`](../../crates/slice-engine/src/net/websocket/mod.rs)):**
  - Zero-dependency RFC 6455 engine (`compute_websocket_accept_key`, 4-byte `u32` XOR masking `apply_websocket_mask_in_place`, `encode_websocket_frame`, `decode_websocket_frame`, `read_websocket_message_from_stream` with fragmented continuation reassembly and automatic `Ping`/`Pong` heartbeats, client `ws://`/`wss://` sessions, server `101 Switching Protocols` upgrade via `Slice.upgradeWebSocket`, `Slice.mockWebSocket`, and per-frame Outbound Egress Secret DLP).
- **Zero-Trust OCap TCP/TLS/UDP Sockets ([`crates/slice-engine/src/net/sockets/`](../../crates/slice-engine/src/net/sockets/mod.rs)):**
  - Powers WinterTC `Slice.connect` / `import { connect } from "cloudflare:sockets"`, `node:net`, `node:tls` (including `startTls()`), and `node:dgram` under all 5 security rings (`NetCap`, Pre-Connect DNS SSRF, Egress Secret DLP, CPU Fuel, and Memory Cage), plus deterministic `Slice.mockSocket` / `Slice.mockUdpSocket`.

---

## 5. WinterTC Minimum Common Web Platform API & `Uint8Array`-Backed `Buffer` + Node Core Tier-1

- **WinterTC Web Platform API ([`crates/slice-engine/src/preludes/js_preludes/`](../../crates/slice-engine/src/preludes/js_preludes/mod.rs)):** `URL` (`__FastUrl` / `FastUrlProto` 1-hop zero-parse HTTP(S) fast path across `new URL(input)` and `new URL(input, base)` with strict WHATWG invalid-`base` `TypeError` parity, unified `URL.prototype` component accessors + read-only `origin` + `[SameObject]` `searchParams` synchronization, `canParse`), `URLPattern` (`CreateDataProperty` `groups`), `URLSearchParams` (zero-`_ensureP()` `get`/`getAll`/`has` raw query scans, inline insertion `sort`, & `%IteratorPrototype%` Web IDL pair iterators), `Headers` (RFC 9110 `tchar` + inline `charCodeAt` CTL validation, `for..in` map initialization, `getSetCookie`, & sorted uncombined `Set-Cookie` `%IteratorPrototype%` pair iterators), `Request` (`__FastReq` 1-hop `Request.prototype` fast path for both string and `URL` inputs), `Response` (`__FastRes` 1-hop `Response.prototype` fast path with iterable/`Map` header fallback, `200..=599` status validation, eager `Response.json` validation/serialization, single authoritative `Headers` `Content-Type`, lossless binary `_u8` bodies, single-pass closed-stream `Response.text()`/`json()`/`bytes()`/`arrayBuffer()` draining over `_closed || _closeRequested` `ReadableStream` bodies, WHATWG `Body` single-use disturbance/lock tracking, `Response.sse`), `fetch`, `EventSource`, `TextEncoder` (`encode`, `encodeInto` with WHATWG `U+FFFD` surrogate replacement), `TextDecoder` (`utf-8` streaming `{ stream: true }`, `ascii`, `iso-8859-1`, `fatal: true`), `btoa`/`atob` (`InvalidCharacterError` `DOMException`), `crypto.randomUUID`, `crypto.getRandomValues`, `crypto.subtle` (`SHA-1/256/384/512`, `HMAC`, `AES-GCM` with `32..=128`-bit tags / `AES-CBC`, `Ed25519`, `ECDSA`, `RSASSA-PKCS1-v1_5`/`RSA-PSS`, `X25519`, `PBKDF2`/`HKDF`, `timingSafeEqual`, JWK/PKCS#8/SPKI/raw), `DOMException`, `Event`, `CustomEvent`, `EventTarget` (capture-aware deduplication + live removed-listener flag), `AbortController`, `AbortSignal` (subclass of `EventTarget`, `timeout`, `any`, `abort`), `Blob` (W3C File API printable-ASCII `type` sanitization), `File`, `FormData` (`%IteratorPrototype%` pair iterators, 128-bit collision-free CSPRNG/deterministic multipart boundaries, native Rust `memchr::memmem::Finder` SIMD RFC 7578 binary multipart parser `__slice_multipart_parse` + `application/x-www-form-urlencoded`), `structuredClone` (`CreateDataProperty` own properties, `Map`-memoized shared `ArrayBuffer` & `SharedArrayBuffer` identity, resizable `ArrayBuffer` & `auto` length-tracking views, array string expandos, `{ transfer }` resizability, `DataCloneError`), `ReadableStream` (sync-closed/pull-free zero-microtask start fast path, WHATWG async `pull` state machine, `reader.closed`, `tee`, bidirectional `pipeTo`/`pipeThrough` with `AbortSignal`, pull-on-demand `ReadableStream.from` with `iterator.return` closing), `WritableStream`, `TransformStream`, `TextEncoderStream`, `TextDecoderStream`, `CompressionStream`, `DecompressionStream`, `Intl` (`DateTimeFormat`, `NumberFormat`, `Collator`, `PluralRules`, `Segmenter`), `navigator`, `location`, and `WebAssembly` (shared per-isolate `wasmi::Store`, live `Memory`/`Global`/`Table`, `ResetMemoryBuffer` detachment, post-trap memory sync, and `ToBigInt64`).
- **Real `Uint8Array`-Backed `Buffer` (`Object.setPrototypeOf(Buffer.prototype, Uint8Array.prototype)`):** True `Uint8Array` subclass (`b instanceof Uint8Array === true`, `Buffer.isBuffer(b) === true`) with `DataView`-accelerated wire-protocol integer readers/writers (`readUInt8/16/32BE/LE`, `readBigUInt64BE/LE`, `writeUInt8/16/32BE/LE`, `writeBigUInt64BE/LE`).
- **Lazy IIFE-Isolated `node:*` Core Modules ([`crates/slice-engine/src/preludes/node_builtins.rs`](../../crates/slice-engine/src/preludes/node_builtins.rs)):** `node:events`, `node:path` (`posix`/`win32`), `node:crypto`, `node:fs` & `node:fs/promises`, `node:util` & `node:util/types`, `node:assert` / `node:assert/strict`, `node:timers` & `node:timers/promises`, `node:os`, `node:url`, `node:buffer`, `node:stream` & `node:stream/web`, `node:http` & `node:https`, `node:zlib`, `node:async_hooks`, `node:string_decoder`, `node:querystring`, `node:net`, `node:tls`, `node:dgram`, `node:dns`, `node:vm`, `node:child_process`, and `node:worker_threads`.
