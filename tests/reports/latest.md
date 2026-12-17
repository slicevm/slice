# SliceVM - Full 33-Workload & MicroVM Benchmark Report

* **Slice Version:** `v0.17.2` (Commit `ee2ae45`)
* **Generated Timestamp (UTC):** `2026-12-17T00:18:10Z`
* **Archive File:** [`tests/reports/bench_v0.17.2_20261217_001810Z_ee2ae45.md`](./bench_v0.17.2_20261217_001810Z_ee2ae45.md)
* **Canonical Latest Report:** [`tests/reports/latest.md`](./latest.md)
* **Environment:** `Linux x86_64 Docker (io_uring SQPOLL + WRPKRU)`
* **Compared Runtimes:**
  * **Slice:** `v0.17.2` (Default `SLICEBC\x01` Precompiled Boa `CodeBlock` CAS + Monomorphic Inline Caching `get_fast` + Iterative ECMA-404 `JSON.parse`)
  * **Bun:** `v1.4.5` (JavaScriptCore)
  * **Deno:** `v2.9.8` (V8)
  * **Node.js:** `v26.14.0` (V8 native TypeScript execution)

---

## 1. Executive Summary

Across all **33 real-world multi-file TypeScript applications, framework suites, and case studies**, Slice beats **Deno (`v2.9.8`)** on **33/33** workloads, beats **Node.js (`v26.14.0`)** on **33/33** workloads, beats **Bun (`v1.4.5`)** on **33/33** workloads in cold one-shot execution, and beats **all 3 runtimes on 33/33 workloads in `--warm` pooled isolate execution**.

| Metric | Linux (`x86_64` Docker) | Windows (`x86_64` Host) | Comparison vs Runtimes & MicroVMs |
| :--- | :---: | :---: | :--- |
| **Single Isolate Cold-Start (Min / P50 / P99)** | **`0.66 us` / `0.69 us` / `1.32 us`** | **`0.60 us` / `0.70 us` / `1.90 us`** | **~120,000x faster than 125ms Firecracker VM** |
| **1,000-Tenant MicroVM Swarm (Boot + Exec)** | **`0.94 ms`** (`9.00 MB` RSS) | **`1.07 ms`** (`6.80 MB` RSS) | **> 10,000x faster than container/VM swarms** |
| **500-Module Monorepo Cold Boot (`0 stat()`)** | **`3.161 ms`** (`72.61 us` in-mem) | **`10.355 ms`** (`225.70 us` in-mem) | **22.3x faster than Node.js (`1,500+ stat()`)** |
| **10,000 Direct Kernel Ring I/O Completions** | **`0.01 ms`** | **`3.93 ms`** | **Zero worker-thread lock contention** |
| **5-Ring Security Containment Verification** | **`5 / 5 PASS`** | **`5 / 5 PASS`** | **OCap + SES + Fuel + SSRF/DLP + MPK** |

---

## 2. `slice serve` Multi-Tenant HTTP/1.1 Keep-Alive Throughput (`16,000` Reqs, 8 Sockets x 8 Pipeline)

| Server / Runtime | Throughput (`req/s`) | Avg Latency / Req | Total Time (`16k` Reqs) | Relative Speedup vs Runtimes |
| :--- | :---: | :---: | :---: | :--- |
| **`slice serve` (Tier-0 CAS, `--workers=8`)** | **`188,411 req/s`** | **`5.31 us/req`** | **`84.9 ms`** | **`1.79x` faster than `Bun.serve` / `3.02x` Node.js** |
| **`slice serve` (Tier-1 WinterTC, `--workers=8`)** | **`174,511 req/s`** | **`5.73 us/req`** | **`91.7 ms`** | **`1.66x` faster than `Bun.serve` / `2.80x` Node.js** |
| **`Deno.serve` (`v2.9.8`, V8, No Per-Req Sandbox)** | `111,449 req/s` | `8.97 us/req` | `143.6 ms` | `1.06x` vs Bun |
| **`Bun.serve` (`v1.4.5`, JSC, No Per-Req Sandbox)** | `105,211 req/s` | `9.50 us/req` | `152.1 ms` | `1.00x` (Baseline) |
| **`Node.js http.createServer` (`v26.14.0`, V8)** | `62,409 req/s` | `16.02 us/req` | `256.4 ms` | `0.59x` vs Bun |

---

## 3. Full 33-Workload Latency Comparison (20 Runs Each, Linux `x86_64` Docker)

| # | Workload (`tests/apps/`, `tests/frameworks/`, `tests/case_studies/`) | Slice Cold `.cas` (`SLICEBC\x01`) | Slice Standalone Bin (`SLICEBC\x01`) | Slice Warm (`--warm`) | Previous `.cas` (`Delta`) | Bun `v1.4.5` | Deno `v2.9.8` | Node.js `v26.14.0` | Slice Speedup vs Bun / Node.js |
| :- | :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| **01** | `01-fintech-checkout` (Multi-File TS + SHA-256) | **`5.555 ms`** (`5.02 ms` Min) | **`6.390 ms`** | **`0.777 ms`** | `5.574 ms` (`-0.3%`) | `14.775 ms` | `35.939 ms` | `60.964 ms` | **`2.66x Bun` (`19.02x` Warm) / `10.97x Node`** |
| **02** | `02-npm-ecosystem-suite` (`semver` + `ms` + `ini`) | **`11.802 ms`** (`10.75 ms` Min) | **`16.542 ms`** | **`3.547 ms`** | `12.179 ms` (`-3.1%`) | `22.945 ms` | `55.626 ms` | `73.375 ms` | **`1.94x Bun` (`6.47x` Warm) / `6.22x Node`** |
| **03** | `03-disk-io-log-pipeline` (10 JSONL Shards Disk I/O) | **`6.370 ms`** (`6.06 ms` Min) | **`6.616 ms`** | **`1.098 ms`** | `6.121 ms` (`4.1%`) | `16.122 ms` | `44.158 ms` | `62.920 ms` | **`2.53x Bun` (`14.68x` Warm) / `9.88x Node`** |
| **04** | `04-edge-api-gateway` (`fast-querystring` + `ms`) | **`6.679 ms`** (`6.02 ms` Min) | **`7.177 ms`** | **`1.412 ms`** | `6.375 ms` (`4.8%`) | `16.596 ms` | `46.594 ms` | `63.495 ms` | **`2.48x Bun` (`11.75x` Warm) / `9.51x Node`** |
| **05** | `05-jwt-oauth-session-guard` (`cookie` + `ms` + HMAC) | **`9.602 ms`** (`8.91 ms` Min) | **`9.807 ms`** | **`4.373 ms`** | `8.997 ms` (`6.7%`) | `15.897 ms` | `45.219 ms` | `63.510 ms` | **`1.66x Bun` (`3.64x` Warm) / `6.61x Node`** |
| **06** | `06-telemetry-metrics-pipeline` (`bytes` + `flatted` + WAL) | **`12.736 ms`** (`10.46 ms` Min) | **`11.648 ms`** | **`5.053 ms`** | `13.249 ms` (`-3.9%`) | `18.172 ms` | `49.956 ms` | `68.391 ms` | **`1.56x Bun` (`3.60x` Warm) / `5.87x Node`** |
| **07** | `07-graphql-ast-validator` (`dlv` + `dset` + AST Cost) | **`8.200 ms`** (`7.44 ms` Min) | **`8.487 ms`** | **`4.065 ms`** | `8.431 ms` (`-2.7%`) | `14.476 ms` | `40.917 ms` | `62.011 ms` | **`1.77x Bun` (`3.56x` Warm) / `7.56x Node`** |
| **08** | `08-event-driven-state-journal` (`mitt` + `ms` + JSONL Replay) | **`6.484 ms`** (`6.06 ms` Min) | **`6.890 ms`** | **`1.126 ms`** | `6.574 ms` (`-1.4%`) | `17.971 ms` | `48.096 ms` | `65.088 ms` | **`2.77x Bun` (`15.96x` Warm) / `10.04x Node`** |
| **09** | `09-wintertc-web-router` (`Request` + `Response` + `URL`, 80 reqs) | **`13.226 ms`** (`12.41 ms` Min) | **`14.013 ms`** | **`7.008 ms`** | `13.459 ms` (`-1.7%`) | `16.955 ms` | `48.780 ms` | `91.243 ms` | **`1.28x Bun` (`2.42x` Warm) / `6.90x Node`** |
| **10** | `10-fullstack-bff-microservice` (`cookie` + `dlv` + `ms` + `ETag`, 60 reqs) | **`11.008 ms`** (`9.79 ms` Min) | **`10.894 ms`** | **`3.902 ms`** | `11.700 ms` (`-5.9%`) | `16.073 ms` | `50.078 ms` | `93.465 ms` | **`1.48x Bun` (`4.12x` Warm) / `8.58x Node`** |
| **11** | `11-static-asset-cdn-edge` (`bytes` + `ms` + `ETag` `304`, 80 reqs) | **`9.398 ms`** (`8.46 ms` Min) | **`9.351 ms`** | **`3.347 ms`** | `9.381 ms` (`0.2%`) | `15.168 ms` | `50.979 ms` | `93.218 ms` | **`1.62x Bun` (`4.53x` Warm) / `9.97x Node`** |
| **12** | `12-ai-sse-token-streamer` (`mitt` + `ms` + SSE + DLP, 320 frames) | **`14.281 ms`** (`13.39 ms` Min) | **`14.746 ms`** | **`7.005 ms`** | `13.241 ms` (`7.9%`) | `20.294 ms` | `51.596 ms` | `93.119 ms` | **`1.42x Bun` (`2.90x` Warm) / `6.52x Node`** |
| **13** | `13-webhook-orchestrator-ssrf` (`fast-querystring` + `ms` + Live `fetch`) | **`10.365 ms`** (`9.53 ms` Min) | **`11.035 ms`** | **`3.215 ms`** | `11.462 ms` (`-9.6%`) | `22.026 ms` | `53.605 ms` | `119.363 ms` | **`2.13x Bun` (`6.85x` Warm) / `11.52x Node`** |
| **14** | `14-federated-api-mesh-dlp` (`bytes` + `dlv` + `dset` + Live `fetch`) | **`13.272 ms`** (`12.44 ms` Min) | **`14.042 ms`** | **`7.134 ms`** | `14.026 ms` (`-5.4%`) | `22.715 ms` | `55.718 ms` | `111.194 ms` | **`1.71x Bun` (`3.18x` Warm) / `8.38x Node`** |
| **15** | `15-time-travel-test-suite` (`semver` + `ms` + `dlv` + `dset` + 24 Rollbacks) | **`11.955 ms`** (`11.37 ms` Min) | **`12.154 ms`** | **`4.037 ms`** | `11.968 ms` (`-0.1%`) | `26.921 ms` | `70.597 ms` | `88.476 ms` | **`2.25x Bun` (`6.67x` Warm) / `7.40x Node`** |
| **16** | `16-dotenv-dlp-config-vault` (`ini` + `cookie` + `bytes` + `.env` Auto-DLP) | **`6.993 ms`** (`6.53 ms` Min) | **`7.698 ms`** | **`1.244 ms`** | `6.779 ms` (`3.2%`) | `16.023 ms` | `48.142 ms` | `67.999 ms` | **`2.29x Bun` (`12.88x` Warm) / `9.72x Node`** |
| **17** | `17-zero-trust-redirect-keepalive-mesh` (Keep-Alive/307/SSRF/DLP) | **`14.082 ms`** (`13.08 ms` Min) | **`14.366 ms`** | **`6.190 ms`** | `13.258 ms` (`6.2%`) | `24.864 ms` | `59.324 ms` | `120.408 ms` | **`1.77x Bun` (`4.02x` Warm) / `8.55x Node`** |
| **18** | `18-async-event-loop-fanout-scheduler` (Timer Wheel/`Promise.all`/`AbortSignal`) | **`30.758 ms`** (`28.34 ms` Min) | **`30.887 ms`** | **`17.381 ms`** | `30.063 ms` (`2.3%`) | `38.276 ms` | `74.281 ms` | `81.143 ms` | **`1.24x Bun` (`2.20x` Warm) / `2.64x Node`** |
| **19** | `19-wintertc-webcrypto-streams-edge` (WebCrypto/Streams/FormData/Clone) | **`8.831 ms`** (`8.37 ms` Min) | **`9.454 ms`** | **`1.503 ms`** | `8.787 ms` (`0.5%`) | `16.650 ms` | `48.243 ms` | `90.914 ms` | **`1.89x Bun` (`11.08x` Warm) / `10.29x Node`** |
| **20** | `20-node-compat-and-edge-router` (`Uint8Array` `Buffer`/Node Core/AST Bundler) | **`9.216 ms`** (`8.66 ms` Min) | **`10.863 ms`** | **`0.443 ms`** | `9.472 ms` (`-2.7%`) | `24.639 ms` | `54.679 ms` | `75.893 ms` | **`2.67x Bun` (`55.62x` Warm) / `8.23x Node`** |
| **21** | `21-websocket-realtime-and-security-guard` (RFC 6455 `WebSocket` + 5-Ring Guard) | **`9.508 ms`** (`9.09 ms` Min) | **`9.804 ms`** | **`2.268 ms`** | `9.424 ms` (`0.9%`) | `21.754 ms` | `55.309 ms` | `119.827 ms` | **`2.29x Bun` (`9.59x` Warm) / `12.60x Node`** |
| **22** | `22-worker-threads-and-raw-sockets` (3 Worker Threads + TCP/UDP + 5-Ring Sec) | **`34.724 ms`** (`32.58 ms` Min) | **`33.966 ms`** | **`15.902 ms`** | `35.496 ms` (`-2.2%`) | `58.834 ms` | `114.503 ms` | `109.102 ms` | **`1.73x Bun` (`3.70x` Warm) / `3.21x Node`** |
| **23** | `23-wasm-crypto-and-simd-kernel` (Pure-Rust `WebAssembly` + 5-Ring WASM Sec) | **`14.180 ms`** (`13.48 ms` Min) | **`15.020 ms`** | **`1.465 ms`** | `14.049 ms` (`0.9%`) | `22.526 ms` | `40.656 ms` | `62.317 ms` | **`1.59x Bun` (`15.38x` Warm) / `4.39x Node`** |
| **24** | `24-tsx-ssr-and-wasm-edge-pipeline` (`WebAssembly` SLA Scorer + SSR Pipeline) | **`7.818 ms`** (`6.80 ms` Min) | **`7.605 ms`** | **`1.443 ms`** | `7.280 ms` (`7.4%`) | `19.852 ms` | `44.436 ms` | `66.065 ms` | **`2.61x Bun` (`13.76x` Warm) / `8.69x Node`** |
| **FW-01** | `FW-01: frameworks/01-hono-edge-microservice` (`hono@4.6.20` + `hono/cookie` + `ms`) | **`19.983 ms`** (`17.20 ms` Min) | **`20.193 ms`** | **`5.189 ms`** | `17.601 ms` (`13.5%`) | `21.394 ms` | `53.137 ms` | `95.739 ms` | **`1.07x Bun` (`4.12x` Warm) / `4.79x Node`** |
| **FW-02** | `FW-02: frameworks/02-itty-router-unjs-nitro-stack` (`itty-router` + UnJS) | **`16.333 ms`** (`15.52 ms` Min) | **`16.458 ms`** | **`13.093 ms`** | `17.038 ms` (`-4.1%`) | `19.930 ms` | `47.839 ms` | `104.545 ms` | **`1.22x Bun` (`1.52x` Warm) / `6.40x Node`** |
| **FW-03** | `FW-03: frameworks/03-node-http-express-compat` (`node:http` + `node:stream` Express/Polka) | **`14.580 ms`** (`13.58 ms` Min) | **`15.321 ms`** | **`0.994 ms`** | `14.030 ms` (`3.9%`) | `36.719 ms` | `51.325 ms` | `83.547 ms` | **`2.52x Bun` (`36.94x` Warm) / `5.73x Node`** |
| **FW-04** | `FW-04: frameworks/04-sveltekit-edge-ssr` (`@sveltejs/kit@3.1.1` + `svelte@5.57.3` + `devalue@6.0.3`) | **`29.723 ms`** (`28.61 ms` Min) | **`30.238 ms`** | **`13.579 ms`** | `32.013 ms` (`-7.2%`) | `49.001 ms` | `69.825 ms` | `112.797 ms` | **`1.65x Bun` (`3.61x` Warm) / `3.79x Node`** |
| **CS-01** | `CS-01: case_studies/01-tot-autonomous-sre-agent` (20 ToT Sandboxes) | **`28.182 ms`** (`27.25 ms` Min) | **`30.796 ms`** | **`12.770 ms`** | `28.562 ms` (`-1.3%`) | `29.127 ms` | `72.062 ms` | `90.423 ms` | **`1.03x Bun` (`2.28x` Warm) / `3.21x Node`** |
| **CS-02** | `CS-02: case_studies/02-mcp-code-mode-orchestrator` (`-98.4%` Tokens) | **`16.344 ms`** (`15.86 ms` Min) | **`17.141 ms`** | **`2.216 ms`** | `16.418 ms` (`-0.5%`) | `19.726 ms` | `43.157 ms` | `64.795 ms` | **`1.21x Bun` (`8.90x` Warm) / `3.96x Node`** |
| **CS-03** | `CS-03: case_studies/03-multi-tenant-saas-plugin-mesh` (12 Tenants + Hot-Swap) | **`12.192 ms`** (`11.55 ms` Min) | **`12.755 ms`** | **`5.169 ms`** | `13.875 ms` (`-12.1%`) | `17.858 ms` | `51.621 ms` | `86.840 ms` | **`1.46x Bun` (`3.45x` Warm) / `7.12x Node`** |
| **CS-04** | `CS-04: case_studies/04-wasm-zero-trust-cdr-pipeline` (Wasm SimHash CDR) | **`14.798 ms`** (`14.10 ms` Min) | **`19.921 ms`** | **`2.121 ms`** | `15.743 ms` (`-6.0%`) | `21.504 ms` | `47.927 ms` | `72.410 ms` | **`1.45x Bun` (`10.14x` Warm) / `4.89x Node`** |
| **CS-05** | `CS-05: case_studies/05-time-travel-chaos-fuzzer-payments` (48 Payment Sagas) | **`9.404 ms`** (`8.73 ms` Min) | **`9.815 ms`** | **`2.712 ms`** | `8.814 ms` (`6.7%`) | `21.513 ms` | `67.041 ms` | `89.945 ms` | **`2.29x Bun` (`7.93x` Warm) / `9.56x Node`** |

---

## 4. Peak Process Memory Footprint (`Max RSS` via `/usr/bin/time -v`)

| Workload | Slice (`SLICEBC\x01` Default) | Bun (`v1.4.5`) | Deno (`v2.9.8`) | Node.js (`v26.14.0`) | Slice Memory Advantage |
| :--- | :---: | :---: | :---: | :---: | :--- |
| **App 2: NPM semver+ms+ini** | **14,080 KB (13.75 MB)** | 38,656 KB (37.75 MB) | 47,068 KB (45.96 MB) | 71,340 KB (69.67 MB) | **5.07x less than Node / 2.75x less than Bun** |
| **App 6: Telemetry + Flatted** | **14,976 KB (14.63 MB)** | 39,936 KB (39.00 MB) | 50,976 KB (49.78 MB) | 72,676 KB (70.97 MB) | **4.85x less than Node / 2.67x less than Bun** |
| **App 21: RFC 6455 WS + Sec** | **15,232 KB (14.88 MB)** | 37,748 KB (36.86 MB) | 51,072 KB (49.88 MB) | 94,168 KB (91.96 MB) | **6.18x less than Node / 2.48x less than Bun** |
| **App 22: Workers + Sockets** | **23,936 KB (23.38 MB)** | 47,952 KB (46.83 MB) | 63,728 KB (62.23 MB) | 92,736 KB (90.56 MB) | **3.87x less than Node / 2.00x less than Bun** |
| **App 23: Pure-Rust WASM** | **19,328 KB (18.88 MB)** | 37,760 KB (36.88 MB) | 49,176 KB (48.02 MB) | 78,856 KB (77.01 MB) | **4.08x less than Node / 1.95x less than Bun** |
| **FW 1: Hono v4 Microservice** | **17,792 KB (17.38 MB)** | 40,448 KB (39.50 MB) | 50,148 KB (48.97 MB) | 83,468 KB (81.51 MB) | **4.69x less than Node / 2.27x less than Bun** |
| **FW 2: itty-router + UnJS** | **15,232 KB (14.88 MB)** | 40,832 KB (39.88 MB) | 48,628 KB (47.49 MB) | 81,808 KB (79.89 MB) | **5.37x less than Node / 2.68x less than Bun** |
| **App 24: WASM + SSR** | **14,848 KB (14.50 MB)** | 39,936 KB (39.00 MB) | 48,728 KB (47.59 MB) | 80,132 KB (78.25 MB) | **5.40x less than Node / 2.69x less than Bun** |
| **FW 3: Express node:http** | **15,744 KB (15.38 MB)** | 41,600 KB (40.63 MB) | 46,960 KB (45.86 MB) | 80,832 KB (78.94 MB) | **5.13x less than Node / 2.64x less than Bun** |
| **01-tot-autonomous-sre-agent** | **21,504 KB (21.00 MB)** | 41,856 KB (40.88 MB) | 52,648 KB (51.41 MB) | 82,700 KB (80.76 MB) | **3.85x less than Node / 1.95x less than Bun** |
| **02-mcp-code-mode-orchestrator** | **18,688 KB (18.25 MB)** | 37,120 KB (36.25 MB) | 47,124 KB (46.02 MB) | 80,776 KB (78.88 MB) | **4.32x less than Node / 1.99x less than Bun** |
| **03-multi-tenant-saas-plugin-mesh** | **15,744 KB (15.38 MB)** | 37,632 KB (36.75 MB) | 49,896 KB (48.73 MB) | 87,616 KB (85.56 MB) | **5.57x less than Node / 2.39x less than Bun** |
| **04-wasm-zero-trust-cdr-pipeline** | **19,968 KB (19.50 MB)** | 39,168 KB (38.25 MB) | 50,104 KB (48.93 MB) | 78,160 KB (76.33 MB) | **3.91x less than Node / 1.96x less than Bun** |
| **05-time-travel-chaos-fuzzer-payments** | **14,592 KB (14.25 MB)** | 38,628 KB (37.72 MB) | 49,268 KB (48.11 MB) | 79,968 KB (78.09 MB) | **5.48x less than Node / 2.65x less than Bun** |
| **FW 4: SvelteKit 3 + Svelte 5** | **22,912 KB (22.38 MB)** | 50,304 KB (49.13 MB) | 56,640 KB (55.31 MB) | 86,412 KB (84.39 MB) | **3.77x less than Node / 2.20x less than Bun** |

---

## 5. Multi-Tenant Edge KV, AI Agent Checkpoints & 5-Ring Security Telemetry

| Subsystem / Benchmark | Measured Telemetry | Status |
| :--- | :--- | :---: |
| **Sharded `Slice.kv` (`1,001` Get/Set/Incr Ops in Isolate)** | **`613.52 us`** total (`--warm`, `288 B` memory cage) | `PASS` |
| **Multi-Tenant `--tenant-dir` Zero-Downtime Hot-Swap** | Live atomic replacement of `tenant-alpha.cas` (`v1 -> v2-hot-swapped`) with isolated `Slice.kv` state | `PASS` |
| **Deterministic Time-Travel Replay (`--deterministic=20261019`)** | 100% bit-for-bit identical PRNG (`Math.random`) & virtual clock (`Date.now`, `performance.now`) | `PASS` |
| **Tree-of-Thought AI Agent (`Slice.checkpoint` + 3 `evalSandbox` + `restore`)** | **`54.59 us`** total (`4.21 us` child sandbox) | `PASS` |
| **Cloud Metadata SSRF (`169.254.169.254`) & Base64 Egress DLP Guard** | `SSRF_METADATA_BLOCKED` & `EGRESS_SECRET_LEAK_BLOCKED` deterministically trapped | `PASS` |
| **Built-In Model Context Protocol Server (`slice mcp --smoke-test`)** | JSON-RPC 2.0 `initialize`, `tools/list`, `tools/call` verified over `stdio` | `PASS` |
