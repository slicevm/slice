# SliceVM - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.18.0` (Commit `b74a22e`)
* **Generated Timestamp (UTC):** `2026-12-18T23:16:32Z`
* **Archive File:** [`tests/reports/bench_v0.18.0_20261218_231632Z_b74a22e.md`](./bench_v0.18.0_20261218_231632Z_b74a22e.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.18.0` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v26.14.0` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v26.14.0`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.67 us` / `0.71 us` / `1.32 us`** | **`1.00 us` / `1.20 us` / `1.60 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`0.94 ms`** (`8.88 MB` RSS) | **`1.51 ms`** (`6.81 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`3.545 ms`** (`131.54 us` in-mem) | **`12.159 ms`** (`206.90 us` in-mem) | **19.9x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`4.64 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`190,079 req/s`** | **`5.26 us/req`** | **`84.2 ms`** | **`2.31x` faster than `Bun.serve` / `3.43x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`144,383 req/s`** | **`6.93 us/req`** | **`110.8 ms`** | **`1.75x` faster than `Bun.serve` / `2.61x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `95,084 req/s` | `10.52 us/req` | `168.3 ms` | `1.15x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `82,371 req/s` | `12.14 us/req` | `194.2 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v26.14.0`, V8)** | `55,382 req/s` | `18.06 us/req` | `288.9 ms` | `0.67x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v26.14.0` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.423 ms`** (`4.92 ms` Min) | **`6.127 ms`** | **`0.856 ms`** | `5.555 ms` (`-2.4%`) | `14.881 ms` | `37.140 ms` | `60.574 ms` | **`2.74x Bun` (`17.38x` Warm) / `11.17x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`12.428 ms`** (`11.16 ms` Min) | **`12.608 ms`** | **`3.310 ms`** | `11.802 ms` (`5.3%`) | `25.369 ms` | `58.728 ms` | `93.314 ms` | **`2.04x Bun` (`7.66x` Warm) / `7.51x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`7.535 ms`** (`6.19 ms` Min) | **`7.123 ms`** | **`1.174 ms`** | `6.370 ms` (`18.3%`) | `25.272 ms` | `46.152 ms` | `66.081 ms` | **`3.55x Bun` (`21.53x` Warm) / `9.28x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`6.562 ms`** (`6.07 ms` Min) | **`6.990 ms`** | **`1.358 ms`** | `6.679 ms` (`-1.8%`) | `16.545 ms` | `45.937 ms` | `64.173 ms` | **`2.52x Bun` (`12.18x` Warm) / `9.78x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`9.626 ms`** (`8.68 ms` Min) | **`10.203 ms`** | **`4.489 ms`** | `9.602 ms` (`0.2%`) | `16.703 ms` | `48.887 ms` | `65.094 ms` | **`1.74x Bun` (`3.72x` Warm) / `6.76x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`11.847 ms`** (`10.66 ms` Min) | **`13.717 ms`** | **`4.802 ms`** | `12.736 ms` (`-7.0%`) | `18.650 ms` | `46.478 ms` | `66.095 ms` | **`1.57x Bun` (`3.88x` Warm) / `5.58x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`7.917 ms`** (`7.52 ms` Min) | **`8.432 ms`** | **`3.591 ms`** | `8.200 ms` (`-3.5%`) | `14.713 ms` | `41.897 ms` | `63.471 ms` | **`1.86x Bun` (`4.10x` Warm) / `8.02x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.460 ms`** (`6.05 ms` Min) | **`6.995 ms`** | **`1.164 ms`** | `6.484 ms` (`-0.4%`) | `18.127 ms` | `51.750 ms` | `69.617 ms` | **`2.81x Bun` (`15.57x` Warm) / `10.78x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`13.449 ms`** (`12.72 ms` Min) | **`13.864 ms`** | **`7.519 ms`** | `13.226 ms` (`1.7%`) | `14.967 ms` | `49.476 ms` | `88.192 ms` | **`1.11x Bun` (`1.99x` Warm) / `6.56x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`10.612 ms`** (`9.59 ms` Min) | **`10.732 ms`** | **`3.721 ms`** | `11.008 ms` (`-3.6%`) | `18.850 ms` | `57.786 ms` | `103.862 ms` | **`1.78x Bun` (`5.07x` Warm) / `9.79x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`11.782 ms`** (`9.66 ms` Min) | **`10.700 ms`** | **`3.027 ms`** | `9.398 ms` (`25.4%`) | `19.832 ms` | `63.308 ms` | `92.135 ms` | **`1.85x Bun` (`6.55x` Warm) / `8.61x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`13.506 ms`** (`12.74 ms` Min) | **`14.068 ms`** | **`6.688 ms`** | `14.281 ms` (`-5.4%`) | `17.511 ms` | `62.286 ms` | `99.024 ms` | **`1.30x Bun` (`2.62x` Warm) / `7.33x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.911 ms`** (`9.66 ms` Min) | **`10.707 ms`** | **`4.035 ms`** | `10.365 ms` (`5.3%`) | `21.177 ms` | `52.697 ms` | `110.388 ms` | **`1.98x Bun` (`5.25x` Warm) / `10.31x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.135 ms`** (`12.18 ms` Min) | **`13.499 ms`** | **`6.937 ms`** | `13.272 ms` (`-1.0%`) | `22.692 ms` | `54.029 ms` | `113.162 ms` | **`1.73x Bun` (`3.27x` Warm) / `8.62x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`11.970 ms`** (`11.14 ms` Min) | **`12.241 ms`** | **`3.495 ms`** | `11.955 ms` (`0.1%`) | `26.736 ms` | `74.483 ms` | `85.102 ms` | **`2.23x Bun` (`7.65x` Warm) / `7.11x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.747 ms`** (`6.26 ms` Min) | **`7.193 ms`** | **`1.276 ms`** | `6.993 ms` (`-3.5%`) | `15.833 ms` | `46.852 ms` | `66.944 ms` | **`2.35x Bun` (`12.41x` Warm) / `9.92x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`13.464 ms`** (`12.54 ms` Min) | **`13.705 ms`** | **`5.932 ms`** | `14.082 ms` (`-4.4%`) | `24.281 ms` | `65.498 ms` | `139.942 ms` | **`1.80x Bun` (`4.09x` Warm) / `10.39x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`32.103 ms`** (`30.41 ms` Min) | **`31.743 ms`** | **`17.512 ms`** | `30.758 ms` (`4.4%`) | `37.549 ms` | `79.233 ms` | `91.596 ms` | **`1.18x Bun` (`2.14x` Warm) / `2.89x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`9.214 ms`** (`8.43 ms` Min) | **`9.373 ms`** | **`1.428 ms`** | `8.831 ms` (`4.3%`) | `15.202 ms` | `46.919 ms` | `89.680 ms` | **`1.65x Bun` (`10.65x` Warm) / `9.73x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`11.183 ms`** (`9.19 ms` Min) | **`11.426 ms`** | **`0.439 ms`** | `9.216 ms` (`21.3%`) | `24.761 ms` | `54.973 ms` | `78.865 ms` | **`2.21x Bun` (`56.40x` Warm) / `7.05x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.603 ms`** (`9.06 ms` Min) | **`10.241 ms`** | **`1.952 ms`** | `9.508 ms` (`1.0%`) | `20.999 ms` | `51.810 ms` | `123.415 ms` | **`2.19x Bun` (`10.76x` Warm) / `12.85x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`34.697 ms`** (`32.64 ms` Min) | **`35.970 ms`** | **`16.252 ms`** | `34.724 ms` (`-0.1%`) | `62.956 ms` | `114.155 ms` | `105.684 ms` | **`1.81x Bun` (`3.87x` Warm) / `3.05x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.466 ms`** (`13.51 ms` Min) | **`14.534 ms`** | **`1.509 ms`** | `14.180 ms` (`2.0%`) | `23.025 ms` | `64.392 ms` | `64.433 ms` | **`1.59x Bun` (`15.26x` Warm) / `4.45x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.626 ms`** (`6.66 ms` Min) | **`7.946 ms`** | **`1.396 ms`** | `7.818 ms` (`-2.5%`) | `20.985 ms` | `56.203 ms` | `67.657 ms` | **`2.75x Bun` (`15.03x` Warm) / `8.87x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`18.154 ms`** (`17.16 ms` Min) | **`18.517 ms`** | **`4.994 ms`** | `19.983 ms` (`-9.2%`) | `23.718 ms` | `58.564 ms` | `93.994 ms` | **`1.31x Bun` (`4.75x` Warm) / `5.18x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`15.742 ms`** (`15.15 ms` Min) | **`16.184 ms`** | **`8.804 ms`** | `16.333 ms` (`-3.6%`) | `19.941 ms` | `45.728 ms` | `87.816 ms` | **`1.27x Bun` (`2.26x` Warm) / `5.58x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`13.910 ms`** (`13.37 ms` Min) | **`14.664 ms`** | **`0.925 ms`** | `14.580 ms` (`-4.6%`) | `37.911 ms` | `52.502 ms` | `84.886 ms` | **`2.73x Bun` (`40.98x` Warm) / `6.10x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`29.600 ms`** (`28.45 ms` Min) | **`31.352 ms`** | **`13.902 ms`** | `29.723 ms` (`-0.4%`) | `46.971 ms` | `73.612 ms` | `118.946 ms` | **`1.59x Bun` (`3.38x` Warm) / `4.02x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`29.945 ms`** (`28.34 ms` Min) | **`31.047 ms`** | **`11.921 ms`** | `28.182 ms` (`6.3%`) | `32.614 ms` | `73.503 ms` | `90.044 ms` | **`1.09x Bun` (`2.74x` Warm) / `3.01x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.467 ms`** (`15.94 ms` Min) | **`17.422 ms`** | **`1.998 ms`** | `16.344 ms` (`0.8%`) | `17.327 ms` | `45.401 ms` | `64.672 ms` | **`1.05x Bun` (`8.67x` Warm) / `3.93x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.349 ms`** (`11.65 ms` Min) | **`13.418 ms`** | **`4.616 ms`** | `12.192 ms` (`1.3%`) | `18.314 ms` | `48.813 ms` | `86.370 ms` | **`1.48x Bun` (`3.97x` Warm) / `6.99x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`14.701 ms`** (`14.04 ms` Min) | **`15.563 ms`** | **`2.349 ms`** | `14.798 ms` (`-0.7%`) | `20.491 ms` | `45.179 ms` | `66.578 ms` | **`1.39x Bun` (`8.72x` Warm) / `4.53x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`9.143 ms`** (`8.13 ms` Min) | **`9.450 ms`** | **`2.482 ms`** | `9.404 ms` (`-2.8%`) | `23.152 ms` | `65.662 ms` | `94.966 ms` | **`2.53x Bun` (`9.33x` Warm) / `10.39x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v26.14.0`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,336 KB (14.00 MB)** | 39,040 KB (38.13 MB) | 47,340 KB (46.23 MB) | 71,820 KB (70.14 MB) | **5.01x less than Node / 2.72x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,464 KB (14.13 MB)** | 40,064 KB (39.13 MB) | 50,560 KB (49.38 MB) | 72,712 KB (71.01 MB) | **5.03x less than Node / 2.77x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,616 KB (15.25 MB)** | 40,128 KB (39.19 MB) | 50,800 KB (49.61 MB) | 94,212 KB (92.00 MB) | **6.03x less than Node / 2.57x less than Bun** |
| **App 22: Workers + Sockets** | **23,808 KB (23.25 MB)** | 47,168 KB (46.06 MB) | 63,408 KB (61.92 MB) | 93,200 KB (91.02 MB) | **3.91x less than Node / 1.98x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,840 KB (19.38 MB)** | 38,400 KB (37.50 MB) | 48,672 KB (47.53 MB) | 79,364 KB (77.50 MB) | **4.00x less than Node / 1.94x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,920 KB (17.50 MB)** | 40,444 KB (39.50 MB) | 50,392 KB (49.21 MB) | 83,088 KB (81.14 MB) | **4.64x less than Node / 2.26x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,232 KB (14.88 MB)** | 40,448 KB (39.50 MB) | 48,748 KB (47.61 MB) | 81,932 KB (80.01 MB) | **5.38x less than Node / 2.66x less than Bun** |
| **App 24: WASM + SSR** | **14,976 KB (14.63 MB)** | 38,144 KB (37.25 MB) | 48,816 KB (47.67 MB) | 79,856 KB (77.98 MB) | **5.33x less than Node / 2.55x less than Bun** |
| **FW 3: Express node:http** | **16,000 KB (15.63 MB)** | 41,216 KB (40.25 MB) | 47,324 KB (46.21 MB) | 81,548 KB (79.64 MB) | **5.10x less than Node / 2.58x less than Bun** |
| **01-tot-autonomous-sre-agent** | **21,760 KB (21.25 MB)** | 41,960 KB (40.98 MB) | 52,724 KB (51.49 MB) | 81,672 KB (79.76 MB) | **3.75x less than Node / 1.93x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,688 KB (18.25 MB)** | 37,376 KB (36.50 MB) | 47,104 KB (46.00 MB) | 78,732 KB (76.89 MB) | **4.21x less than Node / 2.00x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,872 KB (15.50 MB)** | 37,504 KB (36.63 MB) | 50,204 KB (49.03 MB) | 87,436 KB (85.39 MB) | **5.51x less than Node / 2.36x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **20,096 KB (19.63 MB)** | 39,168 KB (38.25 MB) | 50,032 KB (48.86 MB) | 78,220 KB (76.39 MB) | **3.89x less than Node / 1.95x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,464 KB (14.13 MB)** | 38,656 KB (37.75 MB) | 49,536 KB (48.38 MB) | 80,268 KB (78.39 MB) | **5.55x less than Node / 2.67x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **23,040 KB (22.50 MB)** | 49,664 KB (48.50 MB) | 56,508 KB (55.18 MB) | 85,264 KB (83.27 MB) | **3.70x less than Node / 2.16x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`536.92 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`73.51 us`** total (`5.56 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
