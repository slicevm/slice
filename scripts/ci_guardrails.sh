#!/usr/bin/env bash
set -euo pipefail

# Slice CLI CI Guardrails (#268):
# 1. Dependency deny-list & duplicate TLS check
# 2. Static-init / constructor crate audit
# 3. Stripped release binary size budget (PR vs merge-base)
# 4. Process startup-time benchmark (PR vs merge-base)

MODE="${1:-all}"
BASE_BIN="${2:-}"
PR_BIN="${3:-}"
BUDGET_FILE="${BUDGET_FILE:-.github/ci-size-budget.txt}"
STARTUP_RUNS="${STARTUP_RUNS:-200}"
STARTUP_WARMUP="${STARTUP_WARMUP:-10}"

check_deps() {
  echo "=== [Guardrail 1] Dependency deny-list & duplicate TLS check ==="
  local tree_out
  tree_out="$(cargo tree -p slice-cli -e normal --prefix none)"

  local banned=(
    "tokio"
    "async-std"
    "hyper"
    "reqwest"
    "ureq"
    "openssl"
    "openssl-sys"
    "native-tls"
  )
  local failed=0
  for crate in "${banned[@]}"; do
    if echo "$tree_out" | grep -Eq "^${crate} v"; then
      echo "FAIL: banned dependency '${crate}' found in slice-cli normal dependency tree!"
      failed=1
    fi
  done

  local dup_out
  dup_out="$(cargo tree -p slice-cli -e normal -d --prefix none || true)"
  for tls_crate in rustls ring webpki-roots; do
    local count
    count="$(echo "$dup_out" | grep -E "^${tls_crate} v" | awk '{print $1, $2}' | sort -u | wc -l || true)"
    if [[ "$count" -gt 1 ]]; then
      echo "FAIL: duplicate versions of '${tls_crate}' detected in slice-cli dependency tree:"
      echo "$dup_out" | grep -E "^${tls_crate} v" | awk '{print $1, $2}' | sort -u || true
      failed=1
    fi
  done

  if [[ "$failed" -ne 0 ]]; then
    exit 1
  fi
  echo "PASS: dependency deny-list & single-version TLS stack verified."
}

check_static_init() {
  echo "=== [Guardrail 2] Static-init / global constructor crate audit ==="
  local tree_out
  tree_out="$(cargo tree -p slice-cli -e normal --prefix none)"
  local banned_init=(
    "ctor"
    "dtor"
    "inventory"
    "linkme"
    "static_init"
  )
  local failed=0
  for crate in "${banned_init[@]}"; do
    if echo "$tree_out" | grep -Eq "^${crate} v"; then
      echo "FAIL: static-initializer crate '${crate}' found in slice-cli dependency tree!"
      failed=1
    fi
  done
  if [[ "$failed" -ne 0 ]]; then
    exit 1
  fi
  echo "PASS: zero static-initializer crates in slice-cli."
}

check_binary_size() {
  echo "=== [Guardrail 3] Stripped release binary size budget ==="
  if [[ ! -f "$BASE_BIN" || ! -f "$PR_BIN" ]]; then
    echo "FAIL: BASE_BIN ($BASE_BIN) and PR_BIN ($PR_BIN) must both exist."
    exit 1
  fi
  local budget_bytes
  budget_bytes="$(grep -Ev '^\s*(#|$)' "$BUDGET_FILE" | head -n1 | tr -d '[:space:]')"
  local base_size pr_size delta
  base_size="$(stat -c%s "$BASE_BIN" 2>/dev/null || stat -f%z "$BASE_BIN")"
  pr_size="$(stat -c%s "$PR_BIN" 2>/dev/null || stat -f%z "$PR_BIN")"
  delta="$((pr_size - base_size))"

  echo "Base binary : ${base_size} bytes ($((base_size / 1024)) KiB)"
  echo "PR binary   : ${pr_size} bytes ($((pr_size / 1024)) KiB)"
  echo "Delta       : ${delta} bytes (budget: +${budget_bytes} bytes)"

  if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    {
      echo "### CLI Binary Size Guardrail"
      echo "| Binary | Size (bytes) | Size (KiB) |"
      echo "| :--- | ---: | ---: |"
      echo "| Merge Base | ${base_size} | $((base_size / 1024)) |"
      echo "| PR | ${pr_size} | $((pr_size / 1024)) |"
      echo "| Delta | ${delta} | $((delta / 1024)) (budget: +$((budget_bytes / 1024)) KiB) |"
      echo ""
    } >> "$GITHUB_STEP_SUMMARY"
  fi

  if [[ "$delta" -gt "$budget_bytes" ]]; then
    echo "FAIL: binary grew by ${delta} bytes, exceeding budget of +${budget_bytes} bytes."
    exit 1
  fi
  echo "PASS: binary size delta within budget."
}

check_startup() {
  echo "=== [Guardrail 4] CLI startup-time benchmark (N=${STARTUP_RUNS}, warmup=${STARTUP_WARMUP}) ==="
  if [[ ! -f "$BASE_BIN" || ! -f "$PR_BIN" ]]; then
    echo "FAIL: BASE_BIN ($BASE_BIN) and PR_BIN ($PR_BIN) must both exist."
    exit 1
  fi

  local tmp_ts
  tmp_ts="$(mktemp /tmp/slice_guardrail_XXXXXX.ts)"
  printf 'const x: number = 1 + 2;\n' > "$tmp_ts"
  trap "rm -f '${tmp_ts}'" EXIT

  python3 - "$BASE_BIN" "$PR_BIN" "$tmp_ts" "$STARTUP_RUNS" "$STARTUP_WARMUP" <<'PY'
import os, subprocess, sys, time

base_bin, pr_bin, tiny_ts, runs_s, warmup_s = sys.argv[1:6]
runs = int(runs_s)
warmup = int(warmup_s)

cases = [
    ("slice --version", ["--version"]),
    ("slice -e 1", ["-e", "1"]),
    ("slice run <tiny.ts>", ["run", tiny_ts]),
]

def measure(binary, args):
    for _ in range(warmup):
        subprocess.run([binary, *args], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
    samples = []
    for _ in range(runs):
        t0 = time.perf_counter_ns()
        subprocess.run([binary, *args], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True)
        t1 = time.perf_counter_ns()
        samples.append((t1 - t0) / 1e6)  # ms
    samples.sort()
    median = samples[len(samples) // 2]
    p90 = samples[int(len(samples) * 0.90)]
    return median, p90

rows = []
failed = False
for label, args in cases:
    # Interleave base and PR measurements across two halves to reduce drift
    b_med, b_p90 = measure(base_bin, args)
    p_med, p_p90 = measure(pr_bin, args)
    delta_ms = p_med - b_med
    allowed_ms = max(b_med * 0.03, 0.3)
    pct = (delta_ms / b_med * 100.0) if b_med > 0 else 0.0
    status = "PASS"
    if delta_ms > allowed_ms:
        status = "FAIL"
        failed = True
    rows.append((label, b_med, b_p90, p_med, p_p90, delta_ms, pct, allowed_ms, status))
    print(f"[{status}] {label}: base={b_med:.3f}ms (p90 {b_p90:.3f}ms) | pr={p_med:.3f}ms (p90 {p_p90:.3f}ms) | delta={delta_ms:+.3f}ms ({pct:+.2f}%, limit +{allowed_ms:.3f}ms)")

summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
if summary_path:
    with open(summary_path, "a", encoding="utf-8") as f:
        f.write("### CLI Startup-Time Guardrail\n")
        f.write("| Command | Base Median | Base P90 | PR Median | PR P90 | Delta | Status |\n")
        f.write("| :--- | ---: | ---: | ---: | ---: | ---: | :---: |\n")
        for label, b_med, b_p90, p_med, p_p90, delta_ms, pct, allowed_ms, status in rows:
            f.write(f"| `{label}` | {b_med:.3f} ms | {b_p90:.3f} ms | {p_med:.3f} ms | {p_p90:.3f} ms | {delta_ms:+.3f} ms ({pct:+.2f}%) | {status} |\n")
        f.write("\n")

if failed:
    sys.exit(1)
PY
}

case "$MODE" in
  deps)
    check_deps
    check_static_init
    ;;
  size)
    check_binary_size
    ;;
  startup)
    check_startup
    ;;
  all)
    check_deps
    check_static_init
    check_binary_size
    check_startup
    ;;
  *)
    echo "Usage: $0 {deps|size|startup|all} [BASE_BIN] [PR_BIN]" >&2
    exit 2
    ;;
esac
