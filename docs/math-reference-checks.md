# Math reference checks

The engine's Maxima reference suite is `crates/engine/tests/math_reference.rs`. It keeps one known result per supported area: arithmetic, equations, inequalities, calculus, statistics, matrices, vectors, units, and graphs.

These checks are integration tests because most of them launch the locally installed Maxima process. They are marked `#[ignore]` in the default test run so normal document and UI tests do not depend on an external CAS. CI runs them explicitly in the `Maxima-dependent tests` step after installing Maxima and its share packages.

## Skipped checks

The ignored checks are not silently counted as ordinary coverage:

| Area | Check | Reason | CI job |
|---|---|---|---|
| Arithmetic | `arithmetic_reference_cases` | Maxima process | Maxima-dependent tests |
| Equations | `equation_reference_cases` | Maxima process | Maxima-dependent tests |
| Inequalities | `inequality_reference_cases` | Maxima process | Maxima-dependent tests |
| Calculus | `calculus_reference_cases` | Maxima process | Maxima-dependent tests |
| Statistics | `statistics_reference_cases` | Local statistics module (Maxima fallback) | Maxima-dependent tests |
| Matrices | `matrix_reference_cases` | Maxima process and `linearalgebra` package | Maxima-dependent tests |
| Vectors | `vector_reference_cases` | Maxima process | Maxima-dependent tests |
| Units | `unit_reference_cases` | Maxima process and `ezunits` package | Maxima-dependent tests |
| Graphs | `graph_reference_cases` | Maxima process and image generation | Maxima-dependent tests |

The existing ignored tests in `mathcraft.rs` and `mathgraf.rs` follow the same policy. They cover focused regressions and remain separate from this reference matrix; CI's explicit `--ignored` invocation runs both groups.

## Local commands

```text
cargo test -p wordcraft-engine --test math_reference -- --ignored
cargo test -p wordcraft-engine --lib -- --ignored
```

A machine without Maxima should run the normal workspace tests, which intentionally exclude these external-process checks. Linux CI installs `maxima-sage` and `maxima-sage-share`, then exposes the ECL build as `maxima`; this supplies the packages used by the reference suite. `statistics_reference_cases` uses the local statistics module for plain numeric lists, so it does not depend on the ECL build's `descriptive` package. macOS CI should install Maxima through the project-supported package manager before enabling the same command.
