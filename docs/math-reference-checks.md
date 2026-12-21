# Math reference checks

The engine's Maxima reference suite is `crates/engine/tests/math_reference.rs`. It keeps one known result per supported area: arithmetic, equations, inequalities, calculus, statistics, matrices, vectors, units, and graphs.

These checks are integration tests because most of them launch the locally installed Maxima process. Most are marked `#[ignore]` in the default test run so normal document and UI tests do not depend on an external CAS. CI runs the ignored integration checks explicitly in the `Math reference checks` step after installing Maxima and its share packages; that step passes `--ignored`, so it includes the checks marked `#[ignore]`. One check, `statistics_reference_cases`, stays unignored: `math.middel` uses the local statistics module for plain numeric lists, so it runs in the normal engine test step and does not need Maxima. Symbolic inputs still fall back to Maxima's `descriptive` package.

## Skipped checks

The ignored checks are not silently counted as ordinary coverage:

| Area | Check | Reason | CI job |
|---|---|---|---|
| Arithmetic | `arithmetic_reference_cases` | Maxima process | Math reference checks |
| Equations | `equation_reference_cases` | Maxima process | Math reference checks |
| Inequalities | `inequality_reference_cases` | Maxima process | Math reference checks |
| Calculus | `calculus_reference_cases` | Maxima process | Math reference checks |
| Matrices | `matrix_reference_cases` | Maxima process and `linearalgebra` package | Math reference checks |
| Vectors | `vector_reference_cases` | Maxima process | Math reference checks |
| Units | `unit_reference_cases` | Maxima process and `ezunits` package | Math reference checks |
| Graphs | `graph_reference_cases` | Maxima process and image generation | Math reference checks |

`statistics_reference_cases` is not ignored and runs in `Tests (engine integration)`; it covers the local statistics path for plain numeric lists. The existing ignored tests in `mathcraft.rs` and `mathgraf.rs` follow the same policy. They cover focused regressions and remain separate from this reference matrix; CI's explicit `--ignored` invocations run both groups.

## Local commands

```text
cargo test -p wordcraft-engine --test math_reference
cargo test -p wordcraft-engine --test math_reference -- --ignored
cargo test -p wordcraft-engine --lib -- --ignored
```

The first command runs the unignored statistics check. The second runs the Maxima-dependent integration checks, and the third runs the focused ignored tests in `mathcraft.rs` and `mathgraf.rs`. A machine without Maxima should run the normal workspace tests, which intentionally exclude these external-process checks. Linux CI installs `maxima-sage` and `maxima-sage-share`, then exposes the ECL build as `maxima`; this supplies the packages used by the reference suite. `statistics_reference_cases` uses the local statistics module for plain numeric lists, so it does not depend on the ECL build's `descriptive` package. macOS CI should install Maxima through the project-supported package manager before enabling the same command.
