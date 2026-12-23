# WordMat-arbejdsgange i Quill

Denne oversigt beskriver, hvordan brugeren arbejder i WordMat/WordMat+, hvad Quill allerede understøtter, og hvilke arbejdsgange der mangler. Kommandoerne ligger i `crates/engine/src/cmd/mathcraft.rs`, `mathgraf.rs` og `statistics.rs`; dokumentintegrationen ligger i `crates/doc/src/math_edit.rs` og `Session`.

Statusord: **Implementeret**, **Delvist implementeret**, **Mangler**, **Fejl eller begrænsning**, **Kræver UI**, **Kræver motorarbejde**, **Kræver dokumentintegration**.

## Arbejdsgange

| WordMat-arbejdsgang | Quill nu | Status | Detaljer og mangler |
|---|---|---|---|
| Marker udtryk og beregn med genvej | Marker teksten, tryk `Alt+B` (`math.beregn`), eller stå i en ligning og kør Calculate. | Implementeret | Samme kommando kan også kaldes med `math.beregn`. Eksakt/decimal styres af `math.exakt`/`math.decimal`. |
| Indsæt resultat direkte efter udtrykket | `apply_result` erstatter markeringen med `input = svar` og maler svaret grønt. I et ligningsobjekt indsættes ` = svar` efter det markerede udtryk. | Implementeret | Bevarer den oprindelige tekst. Ved en ren ligning med `=` laves WordMat-lignende svar. |
| Genberegn efter redigering | Kør `math.beregn` igen på det redigerede udtryk; `strip_trailing_object`/`strip_trailing_eq` fjerner det gamle grønne svar. | Implementeret | Testet af `edit_then_rerun_replaces_old_answer` og `old_green_answer_is_stripped_on_rerun`. |
| Vælg variabel ved flere mulige variable | Eksplicit `{"var": "y"}` vinder; ved én fri variabel vælges den automatisk; ved flere åbner `mathVarPicker` med kandidaterne. | Implementeret i motor/kommando; kræver UI-dialog | `pick_var` bruger nu `Expr::free_variables()` uden Maxima-kald. UI'et skal vise dialogen og sende valget tilbage. |
| Genbrug definitioner | `math.define` gemmer funktioner/konstanter i `s.math_defs`; hver beregning sender validerede definitioner til Maxima. | Delvist implementeret; kræver dokumentintegration | Virker i samme session. `math_defs` gemmes ikke i dokumentet og mistes ved ny session/genåbning. |
| Arbejd med flere funktioner i samme graf | `math.graf` med `;` mellem kurver, fx `x^2; 2*x+1, -5, 5`, op til 3 kurver. | Delvist implementeret | Hver kurve samples i dag i en separat Maxima-batch. Fælles batch og kurvelegende mangler. |
| Indsæt resultater direkte i dokumentet | `apply_result` indsætter i tekst eller ligningsobjekt; `math.graf` indsætter PNG; `math.formel` indsætter formel som ligning; `math.inserthistorik` indsætter tidligere svar. | Implementeret for tekst, ligninger, grafer og formler | Statistikresultater (`math.deskriptiv`) og distributionsresultater har endnu ingen dokumentformatering. |
| Gem og genåbn matematiske objekter | Ligningsobjekter gemmes i dokumentet; gemte formler i præferencer; grafen er et billede; definitioner/historik er kun session. | Delvist implementeret; kræver dokumentintegration | Grafobjekt med redigering/genåbning og persisterede definitioner mangler. |
| Formelsamling og gemte ligninger | `math.formler` åbner formelvælgeren (interesse, andengrads, geometri, "Mine"); `math.gem` gemmer/fortryder en ligning. | Implementeret | Formel indsættes som nyt ligningsobjekt. Flere kategorier og redigering af gemte formler kan tilføjes. |
| Historik og tidligere resultater | `math.forrige` indsætter seneste svar; `math.historik` viser op til 50 svar; `math.inserthistorik` indsætter et valgt svar. | Delvist implementeret | Historik er per session og gemmes ikke i dokumentet. |
| Enhedskonvertering | Marker `5 km/h to m/s` og vælg Units; `{"float": true}` giver decimal. | Implementeret | Dansk decimalkomma virker i udtryk, grupper og kendte unære funktioner. Enhedsvalidering af mere komplekse udtryk afhænger af Maxima-pakker. |
| Komma som både decimal- og argumentseparator | `math.graense`, `math.taylor`, `math.ligningssystem` og `math.graf` splitter med `split_top_decimal`: komma mellem to cifre er decimal (`0,5`). | Implementeret med skrivekonvention | Efter et tal skal argumentseparatoren have mellemrum for at være entydig, fx `x^2, -2,5, 2,5` og `x+y=3, x-y=0,5`. |
| Trinvise skridt | `math.trin` viser lokale aritmetikskridt samt lineære/andengrads-ligningsskridt med dansk forklaring og verificeret slutresultat. | Delvist implementeret | Kun aritmetik, lineære og andengradsligninger; øvrige opgaver henviser til Solve. |
| Ligningredigering og WordMat-lignende notation | `math_edit.rs` håndterer indsæt/slet, markørbevægelse, autocorrect, brøk/rod/potens/matrix-opbygning og selektion. | Implementeret | Ingen visuel fejlmarkering ud fra `Span` endnu. |

## Typiske sekvenser

### 1. Beregn markeret udtryk

1. Brugeren skriver eller markerer `3x + 2(x+1)` og vælger Simplify (`math.simplify`) – eller Calculate (`Alt+B`, `math.beregn`).
2. Parser og validering kører uden dobbeltparsing; implicit multiplikation og skolenotation håndteres direkte.
3. Maxima returnerer det forenklede udtryk `5*x + 2` (referencecasen verificerer `math.simplify`).
4. Dokumentet får `3x + 2(x+1) = 5⋅x + 2`; svaret er grønt, og markøren står efter svaret.

### 2. Vælg variabel

1. Brugeren markerer `x + y = 3` og vælger Isolate.
2. `Expr::free_variables()` returnerer `["x", "y"]` (eller filtrerer definerede konstanter fra).
3. Uden eksplicit `{"var": ...}` lægges en `mathVarPicker`-anmodning i `s.ui_requests`.
4. UI'et viser dialogen; næste kald med valgt variabel løser ligningen.

### 3. Genbrug definitioner

1. Brugeren markerer `f(x) := x^2 - 4x + 3` og vælger Define (eller sender `{"name": "f(x)", "value": "x^2-4x+3"}`).
2. `parse_definition` validerer højre side og gemmer kanonisk Maxima-kode i `s.math_defs`.
3. Næste beregning sender `s.math_defs` som definitioner til Maxima-servicen.
4. Ved timeout/reset genindlæses definitionerne, når processen genstartes (testet).

### 4. Flere funktioner i samme graf

1. Brugeren markerer `x^2; 2*x+1, -5, 5`.
2. `parse_spec` splitter kurver og interval; `build_spec` genkender eventuelle `f(x)=`/`y=`-præfikser og bruger `free_variables` til at vælge `x`.
3. Hver kurve samples via Maxima og tegnes i samme PNG med farverne blå, rød og grøn.
4. Billedet erstatter markeringen. I dag kan grafen ikke genåbnes som et redigerbart objekt; næste skridt er `GraphSpec`-serialisering.

### 5. Genberegn efter redigering

1. Efter et svar som `3x + 2(x+1) = 5⋅x + 2` ændrer brugeren udtrykket.
2. Når brugeren kører Calculate igen, fjerner `math_input`/`strip_green_prefix`/`strip_trailing_object` det gamle grønne svar.
3. Det nye svar indsættes, så der ikke står to svar efter hinanden.

### 6. Gem og genåbn

| Objekt | Nu | Mangler |
|---|---|---|
| Ligning | Gemmes som `InlineObject::Equation` i dokumentet og kan redigeres med `math_edit.rs`. | Fejlsteder kan markeres visuelt med spans. |
| Formel | Gemmes i `prefs.saved_equations` og vises i "Mine". | Redigering/import/eksport af gemte formler. |
| Historik | Kun i `Session` (op til 50). | Persistens i dokument/præferencer. |
| Definitioner | Kun i `Session::math_defs`. | Gemmes i dokumentet og genindlæses ved åbning. |
| Graf | PNG-billede med kort alt-tekst. | Redigerbart grafobjekt med specifikation, akser, farver, punkter og analyser. |
| Statistik | Kun JSON fra `math.deskriptiv`; ingen tabel/dokumentobjekt. | Tabel-/datasætobjekt og indsættelse. |

## Arbejdsgange der kræver nye motor- eller UI-dele

1. **Grafredigering:** åbn eksisterende graf, ændr funktioner/interval/akser/farver, gem igen.
2. **Grafanalyse:** nulpunkter, ekstrema, skæringspunkter, tangenter og arealer direkte fra grafen.
3. **Regression og statistik:** vælg datasæt, vælg model, få ligning, residualer og graf.
4. **Sandsynlighed:** fordelingsdialog med sandsynlighed, fraktil, konfidensinterval og hypotesetest.
5. **Persistente definitioner:** gem i dokumentet, genindlæs ved åbning, og vis tydeligt hvilke definitioner der er aktive.
6. **Cancel:** UI-knap der kalder `MaximaService::cancel()` på en lang beregning.

## Designprincip

Nye arbejdsgange skal bygge på eksisterende kommandoer og `Session`/`math_edit`:

- udvid `MathError`/`MathResult` i stedet for at parse fejl- og resultattekst i UI'et,
- genbrug `Session::math_defs`, `math_last`, `math_history` og `math_decimal`,
- behold `math.maxima` som eksplicit raw escape hatch,
- bevar eksisterende genveje (`Alt+B`, `Alt+L`, `Alt+M`) og WordMat-adfærden med grønt svar og genberegning.
