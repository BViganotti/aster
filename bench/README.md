# Benchmarks

Twenty small programs exercise the optimizer. The harness compiles each program
twice (unoptimized and optimized), executes both WebAssembly modules in the
in-repo runtime, checks that outputs agree, and compares executed instruction
counts. The geometric mean speedup is reported by `cargo test --test bench`.

The programs are microbenchmarks, not application workloads: constant folding,
dead pure expression elimination, inlining, and loop-invariant code motion are
the intended targets. The instruction count includes the runtime dispatcher,
which makes the reported speedup conservative.
