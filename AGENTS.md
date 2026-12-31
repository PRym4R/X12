# X12 engineering rules

## Hardware first

- Prefer the real GPU, kernel driver and production code path for graphics work.
  Record the render node, renderer, driver, output path and build configuration.
  Check for software fallback explicitly.
- Protect active displays and other sessions. Use an isolated output for tests
  that take DRM master or change display state. Restore state on every exit.
- Keep hardware acceptance criteria open when the required device, permissions
  or capabilities are unavailable. Report the exact blocker and any narrower
  checks that passed.

## Completion and evidence

- Never present a stub, mock, fixture, hardcoded result or silent fallback as
  a working feature. Label simulations and keep test substitutes out of
  production paths. Exercise failures and verify the result independently.
- Mark a roadmap item complete only after its stated acceptance checks pass.
  Distinguish GPU composition, physical scanout and release synchronization.
  A successful import alone establishes none of the later stages.
- Keep changes reviewable. Preserve unrelated work and exclude credentials,
  private configuration and generated artifacts from commits.

## Benchmarks

- Report the actual metric, units, workload, hardware, software versions,
  command, sample count, warmup, comparison baseline and measurement boundaries.
  Use comparable workloads and disclose variance, failures and exclusions.
- Never substitute a proxy for the requested metric. CPU time differs from wall
  time. A frame over budget does not establish a missed refresh. File output
  cannot establish monitor latency. Label estimates and unmeasured quantities.
- Verify output correctness outside the timed region. Retain reproducible
  instructions and report regressions alongside improvements.

## After every step

Report all four items to the user, including for failed or blocked steps.

1. **What ran** — commands, configuration, devices and pass/fail status.
2. **What was measured** — observations, units and sample counts where relevant.
3. **Limitations** — missing coverage, fallbacks, blockers and remaining work.
4. **Changed files** — exact repository paths, including additions and deletions.

Use “none” when a category is empty. Never invent a result.
