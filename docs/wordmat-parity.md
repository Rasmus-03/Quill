# WordMat parity – funktionsaudit

Denne audit sammenligner Quills math-funktioner med WordMat/WordMat+ ud fra den eksisterende kode og tests på `gap-5-tracking-edge-cases` efter PR #6 og P1/P2-forbedringerne. Den erstatter ikke motordokumentationen i [`math-engine-roadmap.md`](math-engine-roadmap.md) eller testoversigten i [`math-test-cases.md`](math-test-cases.md).

## Metode

Hver funktion er undersøgt i den eksisterende implementering før nogen ændring:

- kommandoer og specifikationer: `crates/engine/src/cmd/mathcraft.rs`, `mathgraf.rs`, `statistics.rs`, `advanced_math.rs`
- motor: `crates/engine/src/math/*`, `crates/engine/src/maxima.rs`
- dokumentintegration: `crates/engine/src/session.rs`, `crates/doc/src/math_edit.rs`, `insert.picture`
- tests: `cargo test --workspace -q`, `crates/engine/tests/math_reference.rs` og ignored Maxima-tests

Statusordene nedenfor følger opgaven: **Implementeret**, **Delvist implementeret**, **Mangler**, **Fejl eller begrænsning**, **Kræver UI**, **Kræver motorarbejde**, **Kræver dokumentintegration**. En funktion kan have flere statusord, fx *Delvist implementeret; kræver UI*.

## Kort konklusion

- Algebra, calculus, matrix/vektor, enheder, formelsamling og grundlæggende graftegning er til stede gennem den eksisterende Maxima-backend.
- Quill har allerede en intern AST, parser, validering, codegen, vedvarende Maxima-service, strukturerede fejl og redigerbare ligningsobjekter.
- De største produkt-huller er **grafobjektet**, **statistik/regression med kommandoer og UI**, **sandsynlighedsinferens som kommandoer**, **komplekse tal og trekantsløser**, samt **persistente definitioner og genåbning af matematiske objekter**.
- Mange WordMat-opgaver kan allerede løses som udtryk eller via `math.maxima`, men mangler den dedikerede WordMat-knap, dialog, formatering eller dokumentindsættelse.

## 1. Algebra

| Funktion | Status | Findes og er korrekt | Brugerarbejdsgang | Formatering og dokument | Mangler / næste skridt |
|---|---|---|---|---|---|
| Beregning (`math.beregn`) | Implementeret | Ja: beregner udtryk, ligninger og uligheder i eksakt/decimal-tilstand; `2 + 3 * 4 = 14` er dækket. `e` er Eulers tal og `ln` er den naturlige logaritme (`ln(e) = 1`, `e^x = 2` giver `x = ln(2)` eller numerisk `0.693147`). En ligning som `cos(x) = x` giver numerisk løsning med SolveReal og en tydelig fejl uden SolveReal, i stedet for et falsk svar. | Vælg eller stå i en ligning, brug `Alt+B`/Calculate. | Indsætter `udtryk = svar` i dokumentet; svar males grønt; i ligningsobjekt indsættes efter udtrykket. | Flere lokale skridt og bedre forklaring af decimal-tilstand kan tilføjes. |
| Eksakt beregning (`math.exakt`) | Implementeret | Ja: sætter eksakt tilstand som standard (`s.math_decimal = false`). | Knap i More-gruppen. | Resultatets form afhænger af Maxima; `1/3` bevares eksakt. | Ingen kendte blokerende fejl. |
| Numerisk/decimal beregning (`math.decimal`, `math.numeric`) | Implementeret | Ja: decimal-tilstand eller `float(...)`; `sin(1,5)` giver ca. `0,9975`. | Exact/Decimal-knapper og Decimal-kommando. | Tal formateres med dansk decimalvisning i dokumentet. | Flere indstillinger for antal decimaler er ikke en del af kommandoen. |
| Forenkling (`math.simplify`) | Implementeret | Ja: prøver `ratsimp`, `trigsimp`, `radcan`, `factor` og vælger korteste svar. | Marker udtryk og vælg Simplify. | Indsættes efter udtrykket med `=`, grønt svar. | Valget af "korteste streng" er en heuristik og bør på sigt erstattes af en struktureret resultatmodel. |
| Faktorisering (`math.factor`) | Implementeret | Ja: Maxima `factor`. | Marker udtryk og vælg Factor. | Samme dokumentindsættelse som øvrige algebrakommandoer. | Ingen dedikeret faktoriseringsvisning med mellemtrin. |
| Udvidelse (`math.expand`) | Implementeret | Ja: Maxima `expand`; `3x + 2(x+1)` giver `5*x + 2`. | Marker udtryk og vælg Expand. | Dokumentindsættelse med `=`. | Mellemtrin mangler. |
| Ligningsløsning (`math.solve`, `math.isoler`) | Implementeret | Ja: eksakt `solve`; `math.isoler` bruger SolveReal når installeret, ellers `solve` filtreret til reelle rødder. `x^2=9` giver begge rødder. Eksponentielle ligninger forenkles i `math.solve`, `math.isoler`, `math.beregn` og `math.solvenum`, fx `2^x=8` → `x = 3` og `2^(x+1)=8` → `x = 2`; en ligning som `2^x=10` beholder `x = ln(10)/ln(2)`. En ligning som Maxima kun restater (`cos(x)=x`), afvises som fejl i stedet for at vises som svar; med SolveReal giver `math.isoler`, `math.beregn` og `math.solvenum` i stedet en numerisk løsning. `math.solve` afviser også uisolerede former som `sqrt(x)=-1` → `[sqrt(x) = -1]`; de øvrige kommandoer kontrollerer rødderne og giver `ingen reel løsning`. Identiteter som `0=0` afvises som restater ligning. I blandede svar beholdes de løste rødder, og den uopløste del vises ikke (`x^(2/3)=4` giver `x = 8`). | Marker ligning eller stå i den; vælg Solve/Isolate; `Alt+L` til Isolate. | Løsninger indsættes i dokumentet; `±` udvides til begge grene. | Numerisk sikkerhed for meget komplekse udtryk afhænger af Maxima og timeout. Betingelser for parametre (fx `a ≥ 0` i `sqrt(x)=a` → `x = a^2`) vises endnu ikke, fordi antagelsesmodellen mangler. |
| Numerisk ligningsløsning (`math.solvenum`) | Implementeret | Ja: `nsolve` når SolveReal er installeret og ligningen kun har én ubekendt; ligninger med andre symboler bruger `float(real_solve(...))`, og et `nsolve`-svar bruges kun når det er på formen `var = …`. Uden SolveReal bruger en ligning med én ubekendt, som Maxima kun sender tilbage uændret (`cos(x)=x`), en ren Rust-fallback med bisektion + Newton-Raphson; `cos(x)=x` giver ca. `0.739`, polynomier og ligninger med flere rødder findes på intervallet, og manglende rod giver en tydelig fejl. `guess`/`start` og `from`/`to` vælger henholdsvis startværdi og interval (de kan ikke kombineres) og bruger den numeriske søgning også med SolveReal. `x^2=a` giver begge rødder, `x^2+y=1` for `y` giver `y = 1-x^2`, `x^2=-1` giver `ingen reel løsning`. | Solve numeric-knap eller kommando med `var` og valgfrit `guess`/`from`/`to`. | Samme dokumentindsættelse. | Fallbacken dækker almindelig regning og skolefunktioner (sin, cos, tan, exp, ln, log, sqrt, abs m.fl.) og bruger skaleret tolerance, så små positive minima ikke antages for rødder, og meget små/store rødder bevares. Brugerdefinerede konstanter/funktioner evalueres ikke af fallbacken, men bliver på Maxima-stien; ukendte funktioner eller parametre giver fejl. Uden interval søges i `[-10, 10]`, og højst 64 rødder returneres; numerisk løsning angiver ikke, om der findes flere rødder uden for intervallet. |
| Ligningssystemer (`math.ligningssystem`) | Implementeret | Lineære systemer via `linsolve`; test `x+y=3, 2*x-y=0` består. | Marker system med komma adskilte ligninger. | Løsninger indsættes som svar. | Ikke-lineære systemer har ingen dedikeret kommando (kan køres som Maxima-udtryk/raw). |
| Isolering af variable (`math.isoler`) | Implementeret | Ja: isolerer valgt variabel; eksplicit `{"var": "y"}` eller variabelvælger ved flere variable. | `Alt+L` eller Isolate. | Svar i dokumentet, ligningsobjekt bevares. | Frie variable findes nu i AST'en; brugervalgt variabel er stadig nødvendig ved flere variable. |
| Polynomier | Delvist implementeret | `factor`, `expand`, `solve`, `coeff`-/polynomiel codegen og Maxima dækker mange opgaver. | Ingen samlet polynomie-kommando; brugeren kombinerer kommandoer eller skriver Maxima-udtryk. | Resultatet er tekst/Maxima-output. | Dedikerede polynomie-operationer og grader/koefficientvisning mangler. |
| Uligheder (`math.isoler`, `math.beregn`) | Implementeret | Ja: `to_poly_solve` bruges til uligheder; `x^2 - 4 > 0` giver interval/union. | Marker ulighed, vælg Isolate/Calculate. | `%union` forenkles til dansk `eller`-tekst. | Intervalnotation og tallinjevisning kan forbedres. |
| Definitioner (`math.define`, `math.undefine`) | Delvist implementeret | Ja: validerede funktioner og konstanter gemmes per session; afhængigheder i vilkårlig rækkefølge understøttes. | Marker `f(x) := x^2` eller brug parametre; Undefine fjerner en eller alle. | Definitioner vises som status, ikke som dokumentindhold. | **Kræver dokumentintegration:** definitioner gemmes ikke i .docx/sessionfil og kan gå tabt ved genåbning. |
| Historik og gentagne beregninger (`math.forrige`, `math.historik`, `math.inserthistorik`) | Delvist implementeret | Ja: seneste svar og op til 50 historikpunkter i sessionen. | More-kommandoer/dialog. | Svar kan indsættes igen; historik er ikke en del af filen. | **Kræver dokumentintegration/UI:** ingen gemt historik på tværs af genåbning. |
| LaTeX-eksport (`math.latex`) | Implementeret | Ja: Maxima `tex(...)` via `MaximaCommand::Tex`. | Marker udtryk og vælg To LaTeX. | LaTeX-streng indsættes i dokumentet. | Ingen forhåndsvisning eller formel-objektkonvertering tilbage fra LaTeX. |

## 2. Differential- og integralregning

| Funktion | Status | Findes og er korrekt | Brugerarbejdsgang | Formatering og dokument | Mangler / næste skridt |
|---|---|---|---|---|---|
| Differentiation (`math.diff`) | Implementeret | Ja: `diff(expr, var)`; `diff(sin(x),x)` giver `cos(x)`. | Marker udtryk, vælg Differentiate; `var` kan angives. | Svar indsættes efter udtrykket. | Kommandoen har ikke en separat `order`-parameter. |
| Højereordens differentiation | Delvist implementeret | Maxima kan `diff(f,x,n)` via udtryk/raw; ingen dedikeret knap/parameter. | Brugeren kan skrive `diff(x^3,x,2)` i `math.beregn` eller raw Maxima. | Maxima-output som tekst. | Dedikeret ordreparameter og validering i `math.diff`. |
| Integration (`math.integrate`) | Implementeret | Ubestemt integral via `integrate(expr, var)`; `integrate(x^2,x)` giver `x^3/3`. | Marker udtryk, vælg Antiderivative. | Svar indsættes efter udtrykket. | Kun ubestemt integral i selve kommandoen. |
| Bestemte integraler | Delvist implementeret | Maxima kan `integrate(f,x,a,b)` via `math.beregn`/raw; der findes ingen dedikeret `math.integrate`-parameter for grænser. | Skriv integraludtrykket eller brug raw Maxima. | Maxima-output som tekst. | **Kræver motorarbejde/UI:** grænser, arealfortolkning og numerisk integral. |
| Ubestemte integraler | Implementeret | Ja: se `math.integrate`; test `integrate(x^2,x)` består. | Marker udtryk og vælg Antiderivative. | Dokumentindsættelse. | Ingen trinvis visning. |
| Grænseværdier (`math.graense`) | Implementeret | Ja: `limit(expr, var, punkt)` via `MaximaCommand::Limit`; kommandoen accepterer `udtryk, var, punkt`. | Marker f.eks. `sin(x)/x, x, 0` og vælg Limit. | Svar indsættes i dokumentet. | Ensidige grænser/retninger (`+`/`-`) har ingen dedikeret param. |
| Taylorudvikling (`math.taylor`) | Implementeret | Ja: `taylor(expr, var, punkt, orden)`; standard x, 0, 6; maks orden 1000. | Marker `exp(x), x, 0, 3` og vælg Taylor series. | Svar indsættes i dokumentet. | Ingen polynomie- eller restledsvisning. |
| Differentialligninger (`math.solvede`) | Delvist implementeret | Ja: `ode2` bruges; kommandoen kræver, at udtrykket indeholder `diff(...)`; førsteordens eksempel er testet. | Marker `diff(y,x)=y`, vælg Solve ODE. | Svar indsættes i dokumentet. | Højere orden, begyndelsesbetingelser og systemer mangler; fejlkategorier bør udvides. |

## 3. Funktioner og grafer

| Funktion | Status | Findes og er korrekt | Brugerarbejdsgang | Formatering og dokument | Mangler / næste skridt |
|---|---|---|---|---|---|
| Graftegning (`math.graf`) | Delvist implementeret | Ja: sampler op til 3 funktioner via Maxima, tegner PNG med akser, danske tick-labels og spring ved poler. | Marker `x^2, -5, 5` eller `f(x)=x^2; 2*x+1, -5, 5` og vælg Plot graph. | Indsætter PNG-billede som erstatter markeringen; alt-tekst indeholder en kort tekstbeskrivelse. | **Kræver motorarbejde/UI/dokumentintegration:** redigerbart grafobjekt, eksport af data, akse- og farveindstillinger. |
| Flere funktioner i samme koordinatsystem | Implementeret | Ja: op til 3 kurver adskilt med `;`; hver kurve samples og tegnes med egen farve. | Samme `math.graf`-workflow. | Eet PNG-billede. | Flere end 3 kurver og kurvelegende mangler; hver kurve giver pt. en separat Maxima-batch. |
| Nulpunkter | Delvist implementeret | Kan findes med `math.isoler`/`math.solve`, men grafkommandoen beregner eller viser dem ikke. | Brugeren skal selv skrive `f(x)=0` og løse. | Løsning som tekst, ikke markering i graf. | **Kræver motorarbejde/UI:** grafanalyse og markering. |
| Ekstrema | Mangler | Maxima kan differentiere/løse via udtryk, men der er ingen dedikeret ekstremum-kommando eller grafmarkering. | Ingen WordMat-lignende arbejdsgang. | Intet grafobjekt. | **Kræver motorarbejde/UI.** |
| Skæringspunkter | Mangler | Kan i princippet løses ved at sætte to udtryk lig hinanden med `math.isoler`. | Manuelt. | Intet grafobjekt. | **Kræver motorarbejde/UI.** |
| Tangenter | Mangler | Differentialregning findes, men ingen tangentberegning/tegning. | Manuelt via `math.diff` og linje. | Intet grafobjekt. | **Kræver motorarbejde/UI.** |
| Arealer mellem funktioner | Mangler | Bestemte integraler kan skrives som Maxima-udtryk, men der er ingen areal-workflow. | Manuelt. | Intet grafobjekt. | **Kræver motorarbejde/UI.** |
| Punkttabeller | Mangler | Ingen kommando til at generere eller indsætte værditabel for en funktion. | Ingen. | Intet tabelobjekt. | **Kræver motorarbejde/dokumentintegration.** |
| Parameterfremstillinger | Mangler | Ingen parametrisk kurve eller 3D-parametrisering i `mathgraf.rs`. | Ingen. | Intet grafobjekt. | **Kræver motorarbejde/UI.** |
| 3D-grafer | Mangler | `math.rotate3d` roterer en 3D-vektor, men der er ingen 3D-graftegning. | Ingen. | Intet 3D-grafobjekt. | **Kræver motorarbejde/UI.** |
| Redigerbart grafobjekt / genåbning | Mangler | Grafen er et PNG-billede; alt-teksten er kun en kort beskrivelse, ikke en redigerbar specifikation. | Brugeren må vælge specifikationen igen og tegne forfra. | **Kræver dokumentintegration.** | Se roadmap: gem funktioner, intervaller, akser, farver, punkter, nulpunkter/ekstrema og regression i et struktureret objekt. |

## 4. Statistik og regression

| Funktion | Status | Findes og er korrekt | Brugerarbejdsgang | Formatering og dokument | Mangler / næste skridt |
|---|---|---|---|---|---|
| Middelværdi (`math.middel`, `math.deskriptiv`) | Implementeret | Ja: lokalt for numeriske lister med `n-1`-standardafvigelse; symbolsk fallback til Maxima `descriptive`; `[1,2,3,4]` giver `2.5`. | Marker liste eller brug `math.deskriptiv` med `values`. | `math.middel` indsætter svar i dokumentet; `math.deskriptiv` returnerer JSON. | `math.deskriptiv` mangler dokumentformatering/indsættelse. |
| Median | Implementeret | Ja: lokal `Descriptive.median` med lineær interpolation (R type 7); eksponeret via `math.deskriptiv`. | Brug `math.deskriptiv`. | JSON-resultat. | **Kræver UI/dokumentintegration:** ingen WordMat-statistikdialog eller tabelindsættelse. |
| Standardafvigelse (`math.spredning`) | Implementeret | Ja: stikprøve-standardafvigelse (`n-1`) lokalt; Maxima fallback for symbolsk input. | Marker liste og vælg Standard deviation. | Svar indsættes i dokumentet. | Populationsstandardafvigelse mangler som valgmulighed. |
| Varians | Implementeret | Ja: lokal `variance` i `math.deskriptiv`; ikke egen kommando. | Brug `math.deskriptiv`. | JSON. | **Kræver UI:** egen kommando/dialog mangler. |
| Kvartiler, IQR, min/max | Implementeret | Ja: beregnes lokalt og returneres af `math.deskriptiv`. | Brug `math.deskriptiv`. | JSON. | **Kræver UI/dokumentintegration:** boksplot og tabelvisning. |
| Lineær regression | Mangler | Ingen implementationsfunktion eller kommando i `statistics.rs`; Maxima kan `linear_regression`/`fit` manuelt. | Ingen dedikeret arbejdsgang. | Intet resultatobjekt. | **Kræver motorarbejde/UI.** |
| Eksponentiel regression | Mangler | Samme som lineær regression. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Potensregression | Mangler | Samme. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Polynomiel regression | Mangler | Samme. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Sinusregression | Mangler | Samme. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Histogram | Mangler | Ingen `.cmd`-kommando eller grafdata for histogram; kun Graf-PNG til funktioner. | Ingen. | Intet. | **Kræver motorarbejde/UI/dokumentintegration.** |
| Boksplot | Mangler | Kvartiler findes i datamodellen, men ingen tegning. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Residualer | Mangler | Ingen regressionsmodel, der kan beregne residualer. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Datamodel (`Dataset`, `Series`) | Delvist implementeret | Findes i `statistics.rs` som fælles model for serier, men kun beskrivende statistik bruger den i dag. | Ikke eksponeret som dokumenttabel. | Ikke knyttet til dokumentobjekter. | **Kræver dokumentintegration:** tabel-/datasætobjekt og fælles resultatmodel. |

## 5. Sandsynlighedsregning

| Funktion | Status | Findes og er korrekt | Brugerarbejdsgang | Formatering og dokument | Mangler / næste skridt |
|---|---|---|---|---|---|
| Binomialfordeling | Delvist implementeret | `binomial_cdf` i `statistics.rs` er implementeret og testet; ingen `math.*`-kommando. | Ingen UI-kommando. | Intet dokumentresultat. | **Kræver motorarbejde/UI:** sandsynligheder, fraktiler og fordelingsobject. |
| Normalfordeling | Delvist implementeret | `normal_cdf` og `normal_quantile` er lokalt implementeret (Hastings/bisection) og testet; ingen kommando. | Ingen. | Intet. | **Kræver UI/dokumentintegration.** |
| Sandsynligheder | Delvist implementeret | Beregningskerner for normal, binomial, chi-i-anden og t findes; ingen samlet sandsynlighedskommando. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Fraktiler | Delvist implementeret | `normal_quantile` findes; ingen generel fraktilkommando eller binomial-/t-fraktil. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Konfidensintervaller | Delvist implementeret | `confidence_mean` (z) og `confidence_mean_t` findes og er testet; ingen kommando. | Ingen. | Intet. | **Kræver UI/dokumentintegration.** |
| Hypotesetest | Delvist implementeret | `t_test_one_sample` og chi-i-anden-test findes og er testet; ingen kommando. | Ingen. | Intet. | **Kræver UI/dokumentintegration.** |
| Fordelings- og inferensresultater i dokumentet | Mangler | `statistics.rs` returnerer structs/JSON, ikke dokumentindhold. | Ingen. | Intet. | **Kræver dokumentintegration/resultatmodel.** |

## 6. Øvrigt

| Funktion | Status | Findes og er korrekt | Brugerarbejdsgang | Formatering og dokument | Mangler / næste skridt |
|---|---|---|---|---|---|
| Matricer (`matrix(...)`, `math.matrixTranspose`, `math.matrixRank`, `math.matrixEigenvectors`) | Implementeret | Ja: parseren accepterer `matrix([1,2],[3,4])`; `transpose`, `rank`, `eigenvectors` er kommandoer i `advanced_math.rs`. | Marker matrix og vælg Matrix-kommando. | Resultat indsættes i dokumentet som tekst; matrixformatering er Maxima-tekst. | Dedikerede matrix-redigeringsdialoger og pænere matrixdokumentobjekter mangler. |
| Determinanter (`math.determinant`) | Implementeret | Ja: `determinant(matrix([1,2],[3,4])) = -2`; testet. | Marker matrix og vælg Determinant. | Indsættes i dokumentet. | Ingen trinvis determinantvisning. |
| Invers matrix (`math.invers`) | Implementeret | Ja: Maxima `invert`; kræver `linearalgebra` prelude. | Marker matrix og vælg Inverse. | Maxima-output i dokumentet. | Fejl for singulær matrix bør have dedikeret forklaring. |
| Egenværdier (`math.egenvaerdier`, `math.matrixEigenvectors`) | Implementeret | Ja: `eigenvalues` og `eigenvectors` via Maxima. | Matrix-kommandoer. | Output som tekst/liste. | Egenvektorer formateres ikke som dokumentmatricer. |
| Vektorer (`math.vectorDot`, `math.vectorCross`, `math.vectorNorm`, `math.rotate3d`) | Implementeret | Ja: prikprodukt, krydsprodukt, norm og 3D-rotation i `advanced_math.rs`; test for rotationsparametre. | Marker liste/vektor og vælg Vectors/3D. | Resultat i dokumentet. | 2D/3D-vektorgrafik mangler; vinkelenheder og inputvalidering kan udvides. |
| Komplekse tal | Delvist implementeret | Maxima kan regne med `%i` gennem almindelige udtryk/raw, men der er ingen dedikeret kommando, konvertering eller visning. | Brugeren skal kende Maxima-syntaks. | Maxima-output; `%i` oversættes ikke systematisk til dansk notation. | **Kræver motorarbejde/UI:** kompleks notation, polær form og forklaring. |
| Enheder (`math.enhed`, `math.numeric`) | Implementeret | Ja: `5 km/h to m/s` giver `25/18` eller decimal; dansk decimal-komma understøttes nu også i kendte unære funktioner. | Marker `5 km/h to m/s` og vælg Units (evt. `float`). | Svar indsættes i dokumentet. | Enhedsanalyse for sammensatte udtryk og enhedsvalidering i ligninger er delvist afhængig af Maxima-pakker. |
| Trekantsløser | Mangler | Der er formler (Pythagoras, sinus-/cosinusrelation) i formelsamlingen, men ingen interaktiv trekantsløser. | Ingen. | Intet. | **Kræver motorarbejde/UI.** |
| Formelsamling (`math.formler`, `math.formel`, `math.gem`) | Implementeret | Ja: interesse, andengrads- og geometriformler; gemte ligninger vises under "Mine" og kan indsættes. | Formula collection → vælg formel; Save equation gemmer en ligning. | Formel indsættes som nyt ligningsobjekt; gemte formler i præferencer. | Flere formelkategorier og redigering af gemte formler mangler. |
| Ligningsobjekter og redigering | Implementeret | Ja: `crates/doc/src/math_edit.rs` har indsæt/slet, markørbevægelse, autocorrect, brøk/rod/potens/matrix-opbygning, selektion og splice. | Insert equation / `Alt+M`; resultat indsættes i eller efter ligningsobjektet. | Word-lignende matematikobjekt i dokumentet. | Ingen tilsvarende redigerbar visning for grafer eller statistiktabeller. |
| Gem/genåbn af matematiske objekter | Delvist implementeret | Ligningsobjekter gemmes i dokumentet; formler gemmes i præferencer; `math_defs` og historik er kun session. | Gem dokument / genåbn. | Ligninger bevares; grafer bevares kun som billede; definitioner mistes ved ny session. | **Kræver dokumentintegration:** gem definitioner og grafobjekt i dokumentet. |

## 7. Motorstatus efter P1/P2-arbejdet

| Område | Status | Hvad er ændret | Resterende arbejde |
|---|---|---|---|
| P1 parser/notation | Implementeret med kendt begrænsning | Parser læser dansk decimalkomma, implicit multiplikation, kendte unære funktionskald og unicode direkte på brugerens tekst. `parse_school_checked` parser kun én gang. `Span` findes på alle AST-noder, og parser/valideringsfejl viser linje, kolonne og caret. | UI-markering af spans i editoren; brugerdefinerede unære funktioner med decimal-komma (`f(1,5)`) er stadig tvetydige og kræver aritet. |
| P2 semantik | Delvist implementeret | `Expr::free_variables()` finder frie variable i AST'en, udelader konstanter og binder `sum`/`product`-indeks; `pick_var` bruger den uden Maxima-kald; definitionsafhængigheder valideres fortsat i rækkefølge-uafhængige runder. | Matematiske typer, symbolske domæner og ækvivalensanalyse mangler; `integrate`/`diff`-binding og brugerdefinerede funktioners aritet er ikke en fuld symbolsk semantik. |
| P3 Maxima-service | Implementeret | Vedvarende proces pr. session, serialiserede kald, cancel, timeout, output-/inputgrænser, crash-genstart og reset; nye tests dækker genindlæsning efter timeout/reset og isolerede services. | Windows/Linux/macOS-verifikation i CI og UI-knap til cancel; flere reelle integrationsscenarier. |
| P4 resultatmodel | Mangler / kræver motorarbejde | Resultater er fortsat Maxima-strenge, som `pretty_answer`/`parse_linear` fortolker og indsætter. `math.deskriptiv` returnerer JSON og grafen returnerer PNG. | Fælles `MathResult`-enum med tal, udtryk, ligninger, løsningsmængder, intervaller, matricer, statistik og grafer samt renderere til dokument, LaTeX og tekst. Se [`math-engine-roadmap.md`](math-engine-roadmap.md). |

## 8. Prioriterede huller

1. **Grafobjekt og grafanalyse** – størst brugeroplevelsesmangel i forhold til WordMat+.
2. **Statistik- og regressionskommandoer** – beregningskerner og datamodel findes, men regression, histogram, boksplot, residualer og distributioner mangler som kommandoer/UI.
3. **Persistente definitioner og historik** – nødvendigt for en reel arbejdsdag og genåbning af dokumenter.
4. **Resultatmodel (P4)** – nødvendig for pålidelig formatering af løsningsmængder, intervaller, matricer og statistik på tværs af dokument, LaTeX og tekst.
5. **Komplekse tal, trekantsløser og udvidede calculus-workflows** – kan bygges oven på den eksisterende AST og Maxima-backend.
