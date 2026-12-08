//! Regression tests for #284: large precompiled `SLICEBC\x01` programs (> 500 KB) must not
//! suffer a 150-500 ms `boa_engine::Script::parse` cold-load penalty when executed across
//! `prewarm_boa_pool(R)` worker threads with unique per-run tenant IDs or on Run 2.

use crate::{SliceIsolate, compile_source_to_bytecode};
use slice_sandbox::CapabilityToken;
use std::sync::Arc;
use std::time::Instant;

/// Builds a ~560 KB plain IIFE script (similar in structure and AST density to bundled `zod`/`yaml`)
/// that exercises top-level setup and 5 runtime calls, printing a deterministic marker.
fn build_large_iife_bundle() -> String {
    let mut src = String::with_capacity(600_000);
    src.push_str("const __m = (() => {\n");
    src.push_str("  const registry = {};\n");
    // 2,400 distinct schema/validator helper functions (~220 bytes each => ~530 KB total).
    for i in 0..2400 {
        src.push_str(&format!(
            "  function v_{i}(x) {{ if (typeof x !== 'number') return -1; const a = x + {i}; const b = a * 3 - {m}; return b ^ ({i} & 255); }}\n  registry['k_{i}'] = {{ id: {i}, name: 'validator_{i}_payload_padding_text', run: v_{i} }};\n",
            i = i,
            m = i % 17,
        ));
    }
    src.push_str("  return { evalAll(n) { let s = 0; for (let i = 0; i < 5; i++) s += registry['k_' + ((n + i) % 2400)].run(n + i); return s; } };\n");
    src.push_str("})();\n");
    src.push_str("if (typeof globalThis.__leakCheck !== 'undefined') { throw new Error('cross-tenant leak'); }\n");
    src.push_str("globalThis.__leakCheck = 1;\n");
    src.push_str("console.log('LARGE_OK:' + __m.evalAll(42));\n");
    assert!(
        src.len() > 500_000,
        "test bundle must exceed 500 KB, got {} bytes",
        src.len()
    );
    src
}

#[test]
fn test_issue_284_large_precompiled_program_unique_tenants_and_prewarm_program() {
    let program = build_large_iife_bundle();
    let bytecode = Arc::new(compile_source_to_bytecode(&program));
    assert!(
        bytecode.starts_with(crate::boacas::BOACAS_MAGIC),
        "expected SLICEBC container for large plain script"
    );

    let caps = CapabilityToken::pure_compute().with_max_checkpoints(Some(1024));

    // 1. Measure baseline bare-realm execution on a dedicated thread (like `slice run x.cas`).
    let bc_base = Arc::clone(&bytecode);
    let caps_base = caps.clone();
    let baseline_ms = std::thread::spawn(move || {
        let mut iso = SliceIsolate::spawn("baseline-0", 0, caps_base, 50_000_000, 64 * 1024 * 1024);
        let t0 = Instant::now();
        let m = iso
            .execute_bytecode(&bc_base, None)
            .expect("baseline execution must succeed");
        let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(
            m.stdout.iter().any(|s| s.starts_with("LARGE_OK:")),
            "unexpected baseline stdout: {:?}",
            m.stdout
        );
        elapsed
    })
    .join()
    .expect("baseline thread join");

    // 2. Measure single-threaded prewarmed unique-tenant latency (1-thread vs 1-thread) so
    // CPU-constrained CI runners (e.g. 3-vCPU macOS Intel) do not suffer 4-way self-oversubscription.
    let bc_seq = Arc::clone(&bytecode);
    let caps_seq = caps.clone();
    let mut seq_times = std::thread::spawn(move || {
        SliceIsolate::prewarm_boa_pool(4);
        let mut times_ms = Vec::with_capacity(4);
        for seq in 0..4u32 {
            let mut iso = SliceIsolate::spawn(
                format!("fn-284-seq-{}", seq),
                seq,
                caps_seq.clone(),
                50_000_000,
                64 * 1024 * 1024,
            );
            let t0 = Instant::now();
            let m = iso
                .execute_bytecode(&bc_seq, None)
                .expect("sequential unique-tenant execution must succeed");
            let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
            assert!(
                m.stdout.iter().any(|s| s.starts_with("LARGE_OK:")),
                "unexpected stdout on seq={}: {:?}",
                seq,
                m.stdout
            );
            times_ms.push(elapsed);
        }
        times_ms
    })
    .join()
    .expect("sequential prewarmed thread join");

    seq_times.sort_by(|a, b| a.total_cmp(b));
    let median_ms = seq_times[seq_times.len() / 2];
    // Before #284 fix, prewarmed virgin realms fell back to `boa_engine::Script::parse` and
    // ran ~8-15x slower than `from_slicebc_bytes` baseline. Verify 1-thread median stays well
    // within 3.5x (generous ceiling for debug/CI runner jitter; release builds are ~1.0x).
    assert!(
        median_ms <= (baseline_ms * 3.5).max(baseline_ms + 150.0),
        "expected unique-tenant prewarmed median ({:.1} ms) to avoid Script::parse cliff vs baseline ({:.1} ms); seq={:?}",
        median_ms,
        baseline_ms,
        seq_times
    );

    // 3. Concurrent embedder loop from #284: N = 4 threads, R = 4 prewarmed realms each,
    // unique tenant IDs per run (verifies thread-safety and zero cross-tenant leaks).
    let mut handles = Vec::new();
    for tid in 0..4usize {
        let bc = Arc::clone(&bytecode);
        let c = caps.clone();
        handles.push(std::thread::spawn(move || {
            SliceIsolate::prewarm_boa_pool(4);
            for seq in 0..4u32 {
                let mut iso = SliceIsolate::spawn(
                    format!("fn-284-{}-{}", tid, seq),
                    seq,
                    c.clone(),
                    50_000_000,
                    64 * 1024 * 1024,
                );
                let m = iso
                    .execute_bytecode(&bc, None)
                    .expect("unique-tenant execution must succeed");
                assert!(
                    m.stdout.iter().any(|s| s.starts_with("LARGE_OK:")),
                    "unexpected stdout on t={} seq={}: {:?}",
                    tid,
                    seq,
                    m.stdout
                );
            }
        }));
    }
    for h in handles {
        h.join().expect("worker thread join");
    }

    // 4. Explicit `SliceIsolate::prewarm_program` on a worker thread with unique tenants.
    let bc_pw = Arc::clone(&bytecode);
    let caps_pw = caps.clone();
    std::thread::spawn(move || {
        SliceIsolate::prewarm_boa_pool(2);
        SliceIsolate::prewarm_program(&bc_pw, &caps_pw);
        for seq in 0..3u32 {
            let mut iso = SliceIsolate::spawn(
                format!("fn-pw-284-{}", seq),
                seq,
                caps_pw.clone(),
                50_000_000,
                64 * 1024 * 1024,
            );
            let m = iso
                .execute_bytecode(&bc_pw, None)
                .expect("prewarm_program execution must succeed");
            assert!(
                m.stdout.iter().any(|s| s.starts_with("LARGE_OK:")),
                "unexpected prewarm_program stdout: {:?}",
                m.stdout
            );
        }
    })
    .join()
    .expect("prewarm_program thread join");
}
