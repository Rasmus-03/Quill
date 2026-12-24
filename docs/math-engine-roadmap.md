# Math Engine roadmap

Status for Quills eksisterende Math Engine efter PR #6 og den første P1/P2-udbygning. Roadmappet bevarer arkitekturen: **Maxima er fortsat primær CAS-backend**, og dokumenttekst går gennem den interne AST, validering og codegen. Der er ikke oprettet en ny motor eller tilføjet nye runtime-crates.

Relaterede dokumenter:

- [`wordmat-parity.md`](wordmat-parity.md) – funktionsaudit mod WordMat/WordMat+
- [`math-test-cases.md`](math-test-cases.md) – referencecases og testkommandoer
- [`wordmat-workflows.md`](wordmat-workflows.md) – brugerarbejdsgange

## Nuværende arkitektur

```text
dokumenttekst
  -> parser (unicode, dansk decimalkomma, implicit multiplikation, spans)
  -> Expr-AST (med Span på hver node)
  -> validate_ast / validate_ast_located (allowlist, størrelse, dybde)
  -> codegen -> MaximaCommand
  -> MaximaService pr. Session (persistent proces, timeout, cancel, output-grænser)
  -> Maxima-svar
  -> pretty_answer / parse_linear / apply_result
  -> dokument: ligningsobjekt eller tekst med grønt svar
```

## P1 – Parser og notation

### Status

| Del | Status | Implementering |
|---|---|---|
| Dansk decimalkomma | Implementeret med kendt begrænsning | Lexer og `dots_ctx` skelner mellem decimal-komma og argument-komma. Topniveau, gruppering `(1,5)` og kendte unære funktioner som `sin(1,5)`, `sqrt(2,5)` og `cos(0,5)` virker. `[1,5]`, `f(2,5)` og `max(1,5)` beholder komma som separator; raw Maxima-kald som `log(8,2)` beholder også komma som argumentseparator. Kommandoer med argumentseparator (`math.graense`, `math.taylor`, `math.ligningssystem`, `math.graf`) splitter via `split_top_decimal`, hvor komma mellem to cifre er decimal. En brugerdefineret én-argumentfunktion med decimal-komma (`f(1,5)`) kan ikke skelnes fra to argumenter uden aritetskendskab og er dokumenteret som begrænsning. |
| Implicit multiplikation | Implementeret | `3x`, `2(x+1)`, `2sin(x)`, `x(x+1)` og `x2(y)` parses direkte; parseren har allerede implicit multiplikation mellem tilstødende faktorer. |
| Funktionskald vs. multiplikation | Implementeret | Parserens `ident_is_call` bruger allowlist, brugerdefinitioner og den gamle skoleregel: enkeltbogstav eller talafsluttende navn før `(` er multiplikation; ukendte flerledsnavne som `foo(x)` forbliver kald og afvises af valideringen. |
| Variable med flere bogstaver | Implementeret | I almindelig notation bevares flerledsnavne som symboler; beskyttede/definerede navne og `x_1` bevares også i skolenotation. I skolenotation splittes ubeskyttede bogstavfølger som `ac` til `a*c`. |
| Brugerdefinerede funktioner | Implementeret | `math.define` validerer og gemmer kanonisk definition; `validated_defs` resolver afhængigheder i flere runder. Kald til definerede navne accepteres af parser og validering. |
| Unicode-matematik | Implementeret | `− × ÷ ≤ ≥ ≠ √ ∛ ∜ π ° ∞`, superscript og mellempunkt lexes direkte. |
| Brøker, rødder, potenser og grader | Implementeret | `/`, `√`, `∛`, `∜`, `^`, superscript og `°` bygges til AST og kodegenereres til Maxima. |
| Almindelig notation vs. skolenotation | Implementeret | `parse_checked` og `parse_school_checked` deler samme parser; kun `school`-flaget ændrer identifikatorbehandling. I checked notation er et ensomt `e` Eulers tal (`%e`), og `ln` kodegenereres til Maximas `log`; en defineret `e` bevares som variabel, og grafer med `e` som aksevariabel bruger `parse_checked_keep_e`, så `e` forbliver variablen. |
| Source spans i AST | Implementeret i motor/fejl; UI mangler | `Span { start, end }` ligger på hver `Expr`-node. `with_span`, klon og `±`-ekspansion bevarer spans. Parserfejl og valideringsfejl (via `validate_ast_located`) viser linje, kolonne og caret for brugerens oprindelige input. UI'et skal endnu bruge spans til visuel markering. |
| Fjern dobbeltparsing | Implementeret | `parse_school_checked` kalder `parse_notation(..., school=true)` én gang og validerer én gang. Den gamle vej med `parse_checked` først og derefter `dots_ctx` + `split_idents` + ny parse er fjernet. `notation.rs` beholder `dots`/`school_consts` til eksisterende hjælpebrug og kompatibilitetstests; `dots_ctx` og `split_idents` er ikke længere på den normale pipeline. |

### Testdækning

- `math::parse::tests::tracks_source_spans_for_each_node`
- `math::parse::tests::parses_danish_decimal_commas_in_unary_calls_and_groups`
- `math::parse::tests::syntax_errors_show_line_column_and_caret`
- `math::pipeline::tests::direct_parser_handles_school_notation_and_user_names`
- `math::pipeline::tests::spans_point_into_the_original_input_and_errors_are_located`
- `math::pipeline::tests::split_top_decimal_keeps_decimal_commas_together`
- `cmd::mathcraft::tests::commands_split_decimal_commas_correctly` (ignored, kræver Maxima)
- `cmd::mathgraf::tests::spec_parses_ranges_and_prefixes`
- `math::parse::tests::generated_school_expressions_preserve_spans_and_round_trip` (property-based med proptest)
- `math::ast::tests::cloned_and_expanded_nodes_keep_source_spans`

### Resterende P1-arbejde

1. Send `Span` med i den strukturerede fejl til UI'et, så editor-markering kan bruge byte-offsets i stedet for kun tekstmeddelelsen.
2. Understøt decimal-komma i brugerdefinerede unære funktioner, når funktionens aritet er kendt fra `math_defs` (nu bevares `f(2,5)` som to argumenter for at bevare bagudkompatibilitet).
3. Udvid decimal-komma-reglen til eventuelle yderligere kendte flerargumentfunktioner, hvor dansk skolebrug er entydig, fx `log(2,5)`/`ln(2,5)` (allerede unære) og dokumentér grænser for `atan2`.
4. Brug spans i `math_edit.rs` eller UI til at markere det konkrete fejlsted.

## P2 – Matematisk semantik

### Status

| Del | Status | Implementering |
|---|---|---|
| Frie variable i AST | Implementeret | `Expr::free_variables()` traverserer AST'en rekursivt inden for parserens dybdegrænse. Den bevarer rækkefølge, deduplicerer, udelader konstanter (`%pi`, `%e`, `%i`, `inf`, `pi` m.fl.) og binder indeksvariablen i `sum`/`product`. |
| Variabelvalg uden Maxima | Implementeret | `pick_var` og `math.ligningssystem` læser nu frie variable direkte fra AST'en via iterativ `Expr::free_variables()`. `listofvars(...)`/`MaximaCommand::ListOfVars` er fjernet; definitionskonstanter filtreres fra, og eksplicit `{"var": ...}` vinder stadig. |
| Funktioner og argumenter | Delvist implementeret | AST'en skelner `Call { name, args }`, `Symbol`, `List`, `Set` og `Index`. Argument-antal valideres ikke generelt mod brugerdefinerede funktioners parametre; Maxima fanger mange fejl. |
| Definitioner og afhængigheder | Implementeret | `validated_defs` validerer i runder, så en definition må kalde en senere defineret funktion; afviste definitioner kan ikke godkende navne for andre. |
| Symbolsk analyse | Delvist implementeret | Fri-variabelanalyse, `contains_call`, `is_equation`/`is_inequality`, `into_equation`, `expand_plus_minus`, strukturel lighed uden spans og Maxima-baseret forenkling findes. Der er ingen symbolsk domæne-/antagelsesmodel. |
| Matematiske typer | Mangler | `Expr` har syntaktiske noder, ikke typer som tal, funktion, matrix, mængde, ligning eller statistikresultat. |
| Matematisk ækvivalens | Delvist implementeret | `PartialEq` sammenligner AST-struktur og ignorerer spans; egentlig ækvivalens (fx `x+x` og `2x`) kræver Maxima eller en ny kanonisk normalform. |

### Resterende P2-arbejde

1. Tilføj en `MathValue`/`MathType`-klassifikation (tal, udtryk, relation, liste, matrix, mængde, funktion) uden at ændre parserens sikkerhedsgrænse.
2. Valider argumentantal for brugerdefinerede funktioner og brug ariteten til decimal-komma-disambiguering.
3. Udvid free-variable-analysen til bindingsformer som `integrate`/`limit` efter en aftalt semantik, og test det.
4. Byg ækvivalens på Maxima eller en afgrænset kanonisk form, ikke på strenglængde alene.

## P3 – Maxima-service

### Status

`MaximaService` i `crates/engine/src/maxima.rs` er en persistent proces pr. `Session` med delt `Arc<Inner>` så clones kan cancelere et igangværende kald.

| Krav | Status | Eksisterende løsning og test |
|---|---|---|
| Cancellation og samtidige requests | Implementeret | `Mutex` serialiserer requests; `cancel()` øger en epoch og `wait_response` afbryder; `concurrent_requests_keep_their_own_answers` og `cancel_interrupts_an_in_flight_request` dækker det. |
| Session-isolation | Implementeret | Hver `Session::new` opretter sin egen `MaximaService`; ny test `independent_services_keep_isolated_state` beviser separate processer og separat svarstrøm. |
| Korrekt procesafslutning | Implementeret | `reset`, timeout, output-flood og cancel dræber/afslutter barnet; `Drop` rydder op; tests dækker reset, timeout, flood, cancel og crash. |
| Genstart efter timeout | Implementeret | Næste kald starter ny proces; ny test `timeout_restart_reloads_prelude_and_definitions` verificerer både nyt process-start og genindlæsning af prelude/definitioner. |
| Genindlæsning af definitioner | Implementeret | Service cacher kun prelude/definitioner efter succesfuldt kald; efter timeout/reset genindlæses de. `reset_then_request_reloads_prelude_and_definitions` og `failed_request_does_not_cache_prelude_or_definitions` dækker det. |
| Reset af beregningskontekst | Implementeret | `reset()` stopper processen og nulstiller version/state; test `reset_stops_the_process_and_clears_state` og `real_maxima_keeps_session_and_reset_clears_it` (ignored, kræver Maxima). |
| Fejl og ødelagte sessioner | Implementeret | Evaluationsfejl holder processen i live; crash genstartes og prøves én gang; timeout/flood/cancel dræber og genstarter ved næste kald. Strukturerede `MaximaErrorKind` bevares gennem `MathError`. |
| Platformforskelle | Delvist verificeret | Koden har Unix-shell-baseret `FakeMaxima` i tests og platformsgrener for processtart; macOS er verificeret lokalt med Maxima 5.50.0. Windows/Linux bør bekræftes i CI med både fake- og rigtig Maxima. |
| Sikkerhedsgrænser | Implementeret | Inputbytegrænse (64 KB pr. udtryk/definition), argumentgrænse, outputgrænse, 30 s timeout, Unix-hukommelsesgrænse og AST-allowlist er bevaret. |

### Resterende P3-arbejde

1. Kør de nye livscyklustests i CI på Windows, macOS og Linux.
2. Eksponer cancel i UI/kommandolag, så en lang request kan afbrydes uden at vente på timeout.
3. Tilføj en reel Maxima-integrationstest for crash/timeout på tværs af platforme, hvor Maxima er installeret.
4. Overvej at gemme en eksplicit service-generation/fejlhukommelse i `Session`, så UI kan vise "Maxima genstartet" uden at parse fejltekst.

## P4 – Resultatarkitektur

### Nuværende tilstand

Resultater er i dag tekststrenge fra Maxima:

- `pretty_answer` oversætter `%pi`, `%e`, `%union`, bigfloat og `*` til dansk visning.
- `apply_result` indsætter tekst i dokumentet via `parse_linear`/`math_edit` eller som almindelig tekst med grønt svar.
- `math.deskriptiv` returnerer JSON, ikke et dokumentobjekt.
- `math.graf` returnerer et PNG-billede og en kort alt-tekst.
- `math.formel`/`math.gem` arbejder med lineær formeltekst.

Det er funktionelt for enkeltresultater, men skrøbeligt for løsningsmængder, intervaller, matricer, statistik og grafer.

### Foreslået fælles model

```rust
pub(crate) enum MathResult {
    Number { exact: Option<String>, decimal: Option<f64> },
    Expression { ast: Expr, maxima: String },
    Equation { lhs: Expr, rhs: Expr },
    SolutionSet { variable: String, values: Vec<SolutionValue>, domain: Domain },
    Interval { lower: Bound, upper: Bound, variable: String },
    Matrix { rows: Vec<Vec<MathResult>> },
    List { items: Vec<MathResult> },
    Statistics { kind: StatisticKind, values: Vec<(String, MathResult)> },
    Graph(GraphSpec),
}
```

Hver variant skal kunne:

1. `to_document_nodes() -> Vec<MNode>` eller en dokument-kompatibel repræsentation.
2. `to_latex() -> String`.
3. `to_plain_text() -> String` med dansk notation.
4. `to_maxima() -> String` hvor det er meningsfuldt.

Migrering bør ske adaptivt: eksisterende `MaximaCommand`-kald kan først returnere `Raw(String)` og gradvist skifte til strukturerede varianter. `apply_result` kan tage `MathResult` i stedet for `&str`, mens den nuværende strengvej bevares som fallback.

### Konkret næste skridt

1. Indfør `MathResult` med `Raw(String)` plus `Number` og `SolutionSet`; tilføj renderere og tests for `x^2 = 9` og `x^2 - 4 > 0`.
2. Omsæt `math.middel`/`math.deskriptiv` til `Statistics`-resultat med tabelvisning.
3. Brug `MathResult::Matrix` til matrixkommandoerne, så dokumentet får rigtige matrixobjekter i stedet for Maxima-tekst.
4. Test både eksakt og numerisk rendering og sammenlign mod forventede referenceværdier.

## Grafværktøj – videreudvikling

### Nuværende undersøgelse

`crates/engine/src/cmd/mathgraf.rs`:

- `parse_spec` splitter på `;` og genkender `f(x)=`, `y=` og interval `fra, til`.
- `build_spec` normaliserer skolekonstanter (`e` → `%e`, `ln(` → `log(`), vælger variabel og validerer hver kurve.
- `sample` sender ét Maxima-kald pr. kurve med 240 x-værdier i én `makelist(...)` og gemmer `None` som huller ved poler/komplekse værdier.
- `render` tegner PNG med akser, grid og dansk tick-formatering; op til 3 kurver med faste farver.
- `graf` indsætter PNG via `insert.picture` og bruger alt-teksten `Graph: ... (var from ... to ...)`.

### Anbefalet grafobjekt

Et redigerbart objekt bør gemmes som struktureret data (fx JSON i et custom-documentpart eller som skjult bildemetadata, afhængigt af DOCX-kompatibilitet):

```json
{
  "version": 1,
  "variable": "x",
  "range": { "from": -5.0, "to": 5.0 },
  "axis": { "xmin": -5.0, "xmax": 5.0, "ymin": null, "ymax": null },
  "curves": [
    {
      "id": "f1",
      "display": "x^2",
      "latex": "x^2",
      "interval": [-5, 5],
      "color": "#2563eb",
      "line_style": "solid",
      "points": [],
      "computed": {
        "roots": [],
        "extrema": [],
        "intersections": []
      }
    }
  ],
  "regression": null
}
```

Brugeren skal kunne åbne objektet, ændre funktioner, interval, akser, farver/linjetyper og datapunkter og derefter regenerere billedet uden at skrive specifikationen igen. Nødvendige trin:

1. Udvid `mathgraf.rs` med `GraphSpec`-serialisering og versionering.
2. Gem specifikationen i dokumentet, og gør `math.graf` i stand til at opdatere et valgt grafobjekt.
3. Tilføj analysekommandoer (nulpunkter, ekstrema, skæringspunkter, tangenter, arealer) som returnerer `MathResult` og kan tegnes i samme objekt.
4. Tilføj statistik-/regressionsserier til samme grafmodel.

### Flere funktioner i samme Maxima-batch

Ja, det er muligt og bør gøres i næste iteration. I dag koster hver kurve ét `batch`-kald. En ny `MaximaCommand::SampleMany { curves, variable, xs }` kan sende én `makelist` pr. kurve i samme script og returnere en liste af punktlister:

```maxima
[ makelist(errcatch([X, float(ev(expr1, var = X))]), X, xs),
  makelist(errcatch([X, float(ev(expr2, var = X))]), X, xs) ]
```

Fordele: færre IPC-runder, samme fejlgrænse pr. punkt og samme nulstilling ved timeout. Kræver:

- udvid `parse_points` til at læse en liste af serier,
- bevar eksisterende fejlkategori ved delvise fejl,
- test med 3 kurver, poler og timeout,
- undgå at overskride Maxima-inputgrænsen ved mange kurver/240 punkter.

## Prioriteret roadmap

| Prioritet | Opgave | Status | Acceptkriterier |
|---|---|---|---|
| P0 | Grafobjekt med redigering og genåbning | Mangler | En eksisterende graf kan ændres uden ny specifikation; tests dækker gem/genåbn og redigering. |
| P0 | Statistik- og regressionskommandoer | Mangler | Lineær/eksponentiel/potens/polynomiel/sinus-regression, histogram, boksplot og residualer med kommando + test. |
| P1 | Persistente definitioner/historik i dokumentet | Kræver dokumentintegration | Gem og genåbn bevarer `math_defs`, og genberegning virker efter genåbning. |
| P1 | Fælles `MathResult` (P4) | Kræver motorarbejde | Løsningsmængder, intervaller, matricer og statistik renderes som dokument, LaTeX og tekst med tests. |
| P1 | Batch-sampling af flere kurver | Kræver motorarbejde | Én Maxima-batch for op til 3 kurver; samme resultat som nu. |
| P2 | Decimal-komma i brugerdefinerede unære funktioner | Kræver motorarbejde | `f(x) := x^2` accepterer `f(1,5) = 2,25`; flerargumentkald bevarer komma som separator. |
| P2 | Sandsynligheds- og inferenskommandoer | Kræver UI/kommandoer | Binomial/normal, fraktiler, konfidensinterval og t-test eksponeret med dansk formatering. |
| P2 | Trekantsløser og komplekse tal | Kræver motorarbejde/UI | Dedikerede kommandoer med validering og referencecases. |
| P3 | Windows/Linux/macOS livscyklus-CI | Kræver CI | Ignored Maxima-tests og nye livscyklustests kører på alle tre platforme. |
