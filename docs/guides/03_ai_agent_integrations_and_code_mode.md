# Guide 03: AI Agent Integrations & "Code Mode" (`@slicevm/*` & `slice mcp`)

When AI agents write and execute TypeScript/JavaScript directly ("Code Mode"), they can compose loops, math, data transformations, and multi-step tool calls in a single turn instead of burning tokens on back-and-forth JSON tool round-trips. Slice runs that untrusted code in microseconds with deny-by-default permissions, deterministic CPU/memory limits, streaming Egress Secret DLP (blocking raw, hex, URL-encoded, and Base64 secret leaks), and `< 5 us` VFS + KV state rollbacks.

---

## 1. Official JavaScript / TypeScript Packages (`github.com/slicevm/sdk`)

All official npm integrations live in **[`github.com/slicevm/sdk`](https://github.com/slicevm/sdk)** and support seamless **local-to-cloud parity**:
- **Locally**: Omit `SLICE_API_KEY` and install `@slicevm/cli` as a devDependency to run directly against the local `slice` binary with zero daemon or setup.
- **In Production (Slice Cloud)**: Set `SLICE_API_KEY` (or pass `apiKey`) to route execution to managed [Slice Cloud](https://slicevm.com) (`https://api.slicevm.com`) without changing your application code.

### 1.1 Vercel AI SDK (`@slicevm/ai-sdk`)
Full guide: [https://slicevm.com/docs/integrations/ai-sdk/](https://slicevm.com/docs/integrations/ai-sdk/)

```bash
npm install @slicevm/ai-sdk ai
npm install --save-dev @slicevm/cli
```

```typescript
import { generateText, isStepCount } from "ai";
import { executeCode } from "@slicevm/ai-sdk";

const { text } = await generateText({
  model: "anthropic/claude-sonnet-5.5",
  tools: { executeCode: executeCode() },
  stopWhen: isStepCount(5),
  prompt: "Compute the 50th Fibonacci number and format it with commas.",
});
console.log(text);
```

### 1.2 LangChain.js & LangGraph (`@slicevm/langchain`)
Full guide: [https://slicevm.com/docs/integrations/langchain/](https://slicevm.com/docs/integrations/langchain/)

```bash
npm install @slicevm/langchain
npm install --save-dev @slicevm/cli
```

`SliceSandbox` equips LangChain.js and LangGraph agents with sandboxed TypeScript/JavaScript execution, structured outputs, drained VFS artifacts, and multimodal image returns (`imagesToModel: true`) for generated charts and diagrams.

### 1.3 Mastra (`@slicevm/mastra`)
Full guide: [https://slicevm.com/docs/integrations/mastra/](https://slicevm.com/docs/integrations/mastra/)

```bash
npm install @slicevm/mastra
npm install --save-dev @slicevm/cli
```

Adds a zero-trust Slice sandbox tool directly to Mastra agents with identical local (`@slicevm/cli`) and Slice Cloud (`SLICE_API_KEY`) execution.

---

## 2. Claude Code & Cursor (`slice mcp` Code Mode)

Slice includes a built-in JSON-RPC 2.0 Model Context Protocol (MCP) server over stdio (`slice mcp` or `@slicevm/mcp`) with four zero-trust primitives (`slice_eval_ts`, `slice_kv_get`, `slice_kv_set`, `slice_checkpoint`), Egress Secret DLP, and `< 5 us` state rollbacks.

Add to your Claude Code or Cursor `mcpServers` config:

```json
{
  "mcpServers": {
    "slice": {
      "command": "slice",
      "args": [
        "mcp",
        "--allow-read=./workspace",
        "--allow-write=./workspace",
        "--fuel=2000000",
        "--memory=8MB",
        "--audit-egress=auto"
      ]
    }
  }
}
```

### Local Parity for Hosted Slice Cloud MCP Functions (`slice mcp --functions`)
If your project declares `[cloud.functions.*]` or `[cloud.mcp.<name>.tools.*]` in `slice.toml`, expose those exact typed tools locally over stdio with live watch reloads:

```bash
slice mcp --functions --server reports --functions-only --watch
```

See [Chapter 06: AI Agent Sandboxes, Checkpoints & MCP](../general/06_ai_agent_sandbox_checkpoints_and_mcp.md) and [Chapter 10: Slice Cloud from the CLI](../general/10_slice_cloud_cli.md) for full details.

---

## 3. OpenAI Agents SDK (TypeScript via `@slicevm/sdk`)

Wrap `@slicevm/sdk` as a typed function tool so OpenAI Agents can run multi-step TypeScript calculations and data processing safely inside Slice:

```bash
npm install @openai/agents @slicevm/sdk zod
npm install --save-dev @slicevm/cli
```

```typescript
import { Agent, run, tool } from "@openai/agents";
import { z } from "zod";
import { execFileSync } from "node:child_process";

const runTypeScript = tool({
  name: "run_typescript",
  description: "Execute TypeScript in an isolated Slice sandbox with CPU/memory limits and Egress DLP.",
  parameters: z.object({
    code: z.string().describe("TypeScript snippet to evaluate"),
  }),
  execute: async ({ code }) => {
    const out = execFileSync(
      "slice",
      ["run", "--json", "--fuel=2000000", "--memory=8MB", "--audit-egress=auto", "-e", code],
      { encoding: "utf8", timeout: 5000 }
    );
    return JSON.parse(out);
  },
});

const analyst = new Agent({
  name: "DataAnalyst",
  instructions: "Use run_typescript for exact math, JSON transforms, and verification.",
  tools: [runTypeScript],
});

const result = await run(analyst, "Calculate compound interest on $10,000 at 6.5% over 12 years.");
console.log(result.finalOutput);
```

---

## 4. Tree-of-Thought `< 5 us` Rollbacks & Egress Secret DLP

Unlike container or VM sandboxes that require slow disk snapshots or external proxies, Slice provides two agent-native primitives directly inside the runtime:

- **`< 5 us` State Rollbacks (`Slice.checkpoint()` / `Slice.restore()`)**: Snapshot in-memory VFS files and `Slice.kv` state before executing an experimental LLM branch; if the branch fails or violates policy, roll back all side effects in under 5 microseconds.
- **Streaming Egress Secret DLP (`--audit-egress=auto` / `auditSecrets`)**: Blocks exfiltration of registered secrets across `stdout`, `returnValue`, `fetch()`, WebSockets, and sockets -- even if obfuscated in hex, URL-encoding, or Base64/Base64URL.

---

## 5. Rust Embedder Code Mode: `HostToolSet` & Stateful `SliceSession`

Rust applications embedding `slice-engine` directly can expose typed JSON host callbacks (`HostToolSet`) and run multi-turn stateful agent loops (`SliceSession`) without giving untrusted guest code raw credentials or ambient network access:

```rust
use serde_json::json;
use slice_engine::{HostToolSet, SessionConfig, SliceSession};
use slice_sandbox::CapabilityToken;
use std::sync::Arc;

let tools = Arc::new(
    HostToolSet::new().async_tool("lookupOrder", |_ctx, arg| async move {
        let id = arg["id"].as_i64().unwrap_or(0);
        Ok(json!({ "id": id, "total": id * 10 }))
    }),
);

let caps = CapabilityToken::pure_compute()
    .with_virtual_mount("/work")
    .with_extension("tools");

let mut session = SliceSession::new(
    SessionConfig::new("agent-tenant-1")
        .with_capabilities(caps)
        .with_fuel_limit(5_000_000)
        .with_step_fuel_limit(250_000)
        .with_auto_rollback(true)
        .with_host_tools(tools)
        .with_input("orderId", json!(42)),
);

let turn1 = session.eval_step("const order = await lookupOrder({ id: orderId }); order.total");
let turn2 = session.eval_step("order.total * 2");
assert!(turn1.ok && turn2.ok);
assert_eq!(turn2.return_json.as_deref(), Some("840"));
```

- **Fail-closed OCap gating**: Unregistered or ungranted tool calls fail closed with `ERR_SLICE_EXT_DENIED` (supports both namespace-wide `with_extension("tools")` and per-tool `with_extension("tools.lookupOrder")`).
- **Automatic `< 5 us` rollback on trap**: With `.with_auto_rollback(true)` and `.with_step_fuel_limit(...)`, a runaway or throwing turn automatically rolls back VFS + `Slice.kv` mutations while preserving remaining cumulative session fuel for retries.
- **Strict cross-session isolation**: Multiple `SliceSession` instances interleaved on the same thread maintain completely private realms, VFS trees, and `Slice.kv` partitions.
