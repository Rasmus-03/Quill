# Matematiske testcases og verifikation

Denne oversigt beskriver de referencecases og testlag, der dækker WordMat-paritet og P1–P3-arbejdet. Kildefilen til Maxima-referenceintegrationen er `crates/engine/tests/math_reference.rs`.

## Referencecases fra WordMat-opgaver

| Case | Input | Kommando | Forventet resultat | Type | Test / status |
|---|---|---|---|---|---|
| Aritmetik | `2 + 3 * 4` | `math.beregn` | `14` | Eksakt, kører uden Maxima | `arithmetic_reference_cases` (unignored) |
| Skolealgebra | `3x + 2(x+1)` | `math.simplify` | `5⋅x + 2` / `5*x + 2` | Eksakt, Maxima | `school_algebra_reference_cases` |
| Funktionsdefinition | `f(x)=x^2-4x+3` | `math.define` + `f(2)` + `math.beregn` | `-1` | Eksakt, Maxima | `function_definition_reference_cases` |
| Rødder i andengrads | `x^2 - 4x + 3 = 0` | `math.isoler` | rødderne `1` og `3` | Eksakt, Maxima | `function_definition_reference_cases` |
| Dansk decimal i trig | `sin(1,5)` | `math.numeric` | ca. `0.9974949866` | Numerisk, Maxima | `trigonometric_decimal_reference_cases` |
| Eksakt trig | `sin(3/2)` | `math.beregn` | `sin(3/2)` | Eksakt symbolsk, Maxima | `trigonometric_decimal_reference_cases` |
| Ligning | `x^2 - 4 = 0` | `math.isoler` | `x = -2` og `x = 2` | Eksakt, Maxima | `equation_reference_cases` |
| Ligning med decimalrod | `x^2 = 9` | `math.isoler` | `x = -3` og `x = 3` | Eksakt, Maxima | `equation_reference_cases` |
| Ulighed | `x^2 - 4 > 0` | `math.isoler` | `x < -2` eller `x > 2` | Eksakt, Maxima | `inequality_reference_cases` |
| Differentiation | `x^3` | `math.diff` | `3⋅x^2` / `3*x^2` | Eksakt, Maxima | `calculus_reference_cases` |
| Differentiation af trig | `sin(x)` | `math.diff` | `cos(x)` | Eksakt, Maxima | `calculus_reference_cases` |
| Ubestemt integral | `x^2` | `math.integrate` | `x^3/3` | Eksakt, Maxima | `calculus_reference_cases` |
| Udtryksform af diff | `diff(sin(x),x)` | `math.beregn` | `cos(x)` | Eksakt, Maxima | `calculus_reference_cases` |
| Udtryksform af integrate | `integrate(x^2,x)` | `math.beregn` | `x^3/3` | Eksakt, Maxima | `calculus_reference_cases` |
| Eksakt brøk | `1/3` | `math.beregn` | indeholder `1/3` | Eksakt, Maxima | `exact_and_decimal_reference_cases` |
| Decimaltilstand | `1/3` + `math.decimal` | `math.beregn` | indeholder `0.333` | Numerisk, Maxima | `exact_and_decimal_reference_cases` |
| Middelværdi | `[1, 2, 3, 4]` | `math.middel` | `2.5` / `5/2` | Lokal statistik, uden Maxima; ignored i referencefilen, dækket af unignored enhedstest | `statistics_reference_cases` / `middel_plain_numbers_need_no_maxima` |
| Determinant | `matrix([1, 2], [3, 4])` | `math.determinant` | `-2` | Eksakt, Maxima + linearalgebra | `matrix_reference_cases` |
| Vektor | `[3, 4]` | `math.numeric` | `[3,4]` | Numerisk/identitet, Maxima | `vector_reference_cases` |
| Enheder | `5 km/h to m/s` | `math.enhed` | `25/18` eller `1.388…` | Eksakt/numerisk, Maxima + ezunits | `unit_reference_cases` |
| Graf | `x^2, -2, 2` | `math.graf` | PNG-billede indsat i dokumentet | Integration, Maxima + billedgenerering | `graph_reference_cases` |

Referenceintegrationstesterne er markeret `#[ignore]` af hensyn til maskiner uden Maxima, bortset fra aritmetik. CI-jobbet `Math reference checks` kører alle 12 ignored tests med `-- --ignored`, som beskrevet i [`math-reference-checks.md`](math-reference-checks.md); `middel_plain_numbers_need_no_maxima` dækker den lokale statistikvej uden Maxima.

## Nye unit- og regressionstests for P1/P2/P3

| Test | Dækker |
|---|---|
| `math::parse::tests::tracks_source_spans_for_each_node` | `Span` på hver node, byte-offsets i brugerens oprindelige tekst og `3x + 2(x+1)`. |
| `math::parse::tests::parses_danish_decimal_commas_in_unary_calls_and_groups` | `sin(1,5)`, `sqrt(2,5)`, `cos(0,5)`, `(1,5)`, `f(2,5)` og `[1,5]`. |
| `math::parse::tests::syntax_errors_show_line_column_and_caret` | Linje, kolonne, inputlinje og caret ved syntaksfejl. |
| `math::parse::tests::generated_school_expressions_preserve_spans_and_round_trip` | Property-based proptest: genererede skoleudtryk med decimal-komma, implicit multiplikation og `sin(...)` bevarer spans, frie variable og kan roundtrippe gennem Maxima-syntaks. |
| `math::ast::tests::free_variables_come_from_the_ast` | Frie variable, konstanter og `sum`-binding uden Maxima-kald. |
| `math::ast::tests::cloned_and_expanded_nodes_keep_source_spans` | Spans bevares ved kloning og `±`-ekspansion. |
| `math::pipeline::tests::direct_parser_handles_school_notation_and_user_names` | `3x`, `2sin(x)`, decimal-komma, `x2(y)`, flerledsvariabel, brugerfunktion, `ac`, `2pi`, beskyttet funktion og afvisning af `foo(x)`. |
| `math::pipeline::tests::spans_point_into_the_original_input_and_errors_are_located` | Valideringsfejl (allowlist) får linje/kolonne/caret i oprindelig tekst. |
| `math::pipeline::tests::split_top_decimal_keeps_decimal_commas_together` | Komma mellem to cifre bevares som decimalkomma ved opdeling af kommandoargumenter. |
| `math::parse::tests::parses_danish_decimal_commas_in_unary_calls_and_groups` | Dansk decimalkomma i kendte unære kald og grupper; `expand`/`charpoly` beholder komma som argumentseparator; raw Maxima-kald som `log(8,2)` beholder to argumenter. |
| `cmd::mathgraf::tests::spec_parses_ranges_and_prefixes` | Grafspecifikation med dansk decimalkomma i interval: `x^2, -2,5, 2,5`. |
| `cmd::mathcraft::tests::pick_var_uses_ast_free_variables_without_maxima` | Variabelvalg fra AST, eksplicit `var` og filtrering af definerede konstanter uden Maxima. |
| `cmd::mathgraf::tests::e_curve_uses_x_without_a_maxima_probe` | `e^x` vælger `x` som variabel, mens `f(e)=2*e` bevarer `e` som hint. |
| `cmd::mathcraft::tests::commands_split_decimal_commas_correctly` (ignored) | Grænseværdi, Taylor og ligningssystem med dansk decimalkomma: `sin(x)/x, x, 0,5`, `sin(x), x, 0,5, 2`, `x+y=3, x-y=0,5`. |
| `maxima::tests::timeout_restart_reloads_prelude_and_definitions` | Timeout dræber processen; næste kald starter ny proces og genindlæser prelude + definitioner. |
| `maxima::tests::reset_then_request_reloads_prelude_and_definitions` | Reset efterfølges af ny proces og genindlæsning. |
| `maxima::tests::independent_services_keep_isolated_state` | To services har hver sin proces og deler ikke svar/state. |
| Eksisterende `mathcraft`-tests | `implicit_mult_solves`, `unicode_quadratic_solves_both_branches`, `multi_var_opens_picker_not_x`, `four_vars_pushes_dialog`, `system_with_commas_solves`, `limit_with_commas_works`, `determinant_works`, `allowlisted_matrix_functions_compute_through_beregn`, `atan2`-regression, `edit_then_rerun_replaces_old_answer`, fejlkategoritests m.fl. |

## Testlag og kommandoer

### Unit tests

```text
cargo test -p wordcraft-engine --lib math::
cargo test -p wordcraft-engine --lib cmd::mathcraft
cargo test -p wordcraft-engine --lib cmd::mathgraf
cargo test -p wordcraft-engine --lib maxima::tests
```

### Property-based tests

`parse.rs` bruger workspace-afhængigheden `proptest` (samme crate som allerede bruges i `proof`, `formats`, `zotero`, `docx`, `docbin` og `doc`) til at generere skoleudtryk og kontrollere spans, frie variable og AST-roundtrip. Kør med:

```text
cargo test -p wordcraft-engine --lib generated_school_expressions_preserve_spans_and_round_trip
```

### Maxima integrationstests

```text
cargo test -p wordcraft-engine --test math_reference
cargo test -p wordcraft-engine --test math_reference -- --ignored
cargo test -p wordcraft-engine --lib -- --ignored
```

Den første kører den ene unignored check (aritmetik). Den anden kører alle 12 ignored referencecases (inklusive lokal statistik) mod installeret Maxima. Den tredje kører de fokuserede ignored tests i `mathcraft.rs`, `mathgraf.rs` og `maxima.rs`.

### Regressionstests

Eksisterende regressioner dækker bl.a.:

- `pole_solution_is_rejected` – løsning ved pol afvises.
- `old_green_answer_is_stripped_on_rerun` / `edit_then_rerun_replaces_old_answer` – genberegning erstatter gammelt svar.
- `unicode_quadratic_solves_both_branches` – `±`-grene.
- `four_vars_pushes_dialog` – variabelvælger.
- `hostile_document_math_never_reaches_maxima` – sikkerhed.
- `definitions_resolve_dependencies_regardless_of_order` – definitionsafhængigheder.
- `new`: spans, fri-variable, decimal-komma i unære kald, timeout/reset-genindlæsning og isolerede services.

### Dokumentintegrationstests

- `mathcraft.rs`-tests bruger `Session` og `Document`, indsætter tekst/ligning, kører kommandoer og kontrollerer `plain_text` samt at svar og genberegning lander i dokumentet.
- `tests/math_reference.rs` bruger `Session::new(Document::new())`, indsætter input, markerer og verificerer dokumentets tekst og `doc.media` for grafen.
- `mathgraf.rs` tester PNG-rendering, polspring og at `math.graf` indsætter media; selve Maxima-samlingen er ignored.

## Kendte huller i testdækningen

1. Ingen dedikeret test for bestemte integraler, højereordens differentiation eller differentialligninger af højere orden, fordi kommandoerne endnu ikke har de parametre.
2. Ingen regressionstests for statistik-/regressionsfunktioner, fordi de endnu ikke findes som kommandoer.
3. Ingen test af UI-markering af `Span` eller cancel-knap, fordi UI-delen ikke er en del af denne ændring.
4. Windows- og Linux-kørsler af de nye livscyklus- og Maxima-tests bør tilføjes til CI.
5. Grafobjektets gem/genåbn og redigering kan først testes, når objektmodellen er implementeret.
