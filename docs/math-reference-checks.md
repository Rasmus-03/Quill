# Math reference checks

The engine's Maxima reference suite is `crates/engine/tests/math_reference.rs`. It keeps known WordMat-style results per supported area: arithmetic, exact/decimal mode, school algebra, function definitions and roots, decimal trig, equations, inequalities, calculus, statistics, matrices, vectors, units, and graphs.

These checks are integration tests because most of them launch the locally installed Maxima process. All checks except `arithmetic_reference_cases` are marked `#[ignore]` in the default test run so normal document and UI tests do not depend on an external CAS. CI runs the ignored integration checks explicitly in the `Math reference checks` step after installing Maxima and its share packages; that step passes `--ignored`, so it includes all 12 ignored checks. `statistics_reference_cases` is also marked ignored in this suite for a uniform matrix, even though `math.middel` uses the local statistics module for plain numeric lists; the unignored unit test `middel_plain_numbers_need_no_maxima` covers that local path. Symbolic inputs still fall back to Maxima's `descriptive` package.

## Skipped checks

The ignored checks are not silently counted as ordinary coverage:

| Area | Check | Reason | CI job |
|---|---|---|---|
| Arithmetic | `arithmetic_reference_cases` | Local arithmetic path; unignored | Normal engine tests |
| Exact/decimal | `exact_and_decimal_reference_cases` | Maxima process | Math reference checks |
| School algebra | `school_algebra_reference_cases` | Maxima process | Math reference checks |
| Function definitions | `function_definition_reference_cases` | Maxima process | Math reference checks |
| Decimal trig | `trigonometric_decimal_reference_cases` | Maxima process | Math reference checks |
| Equations | `equation_reference_cases` | Maxima process | Math reference checks |
| Inequalities | `inequality_reference_cases` | Maxima process | Math reference checks |
| Calculus | `calculus_reference_cases` | Maxima process | Math reference checks |
| Statistics | `statistics_reference_cases` | Local statistics path, but marked ignored with the reference suite; also covered by unignored unit tests | Math reference checks / normal engine tests |
| Matrices | `matrix_reference_cases` | Maxima process and `linearalgebra` package | Math reference checks |
| Vectors | `vector_reference_cases` | Maxima process | Math reference checks |
| Units | `unit_reference_cases` | Maxima process and `ezunits` package | Math reference checks |
| Graphs | `graph_reference_cases` | Maxima process and image generation | Math reference checks |

The existing ignored tests in `mathcraft.rs`, `mathgraf.rs` and `maxima.rs` follow the same policy. They cover focused regressions and lifecycle checks and remain separate from this reference matrix; CI's explicit `--ignored` invocations run both groups.

## Local commands

```text
cargo test -p wordcraft-engine --test math_reference
cargo test -p wordcraft-engine --test math_reference -- --ignored
cargo test -p wordcraft-engine --lib -- --ignored
```

The first command runs the one unignored arithmetic check. The second runs all 12 ignored reference checks (including statistics), and the third runs the focused ignored tests in `mathcraft.rs`, `mathgraf.rs` and `maxima.rs`. A machine without Maxima should run the normal workspace tests, which intentionally exclude these external-process checks. Linux CI installs `maxima-sage` and `maxima-sage-share`, then exposes the ECL build as `maxima`; this supplies the packages used by the reference suite. macOS CI should install Maxima through the project-supported package manager before enabling the same command.
