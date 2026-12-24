# Fase 0-testprotokol: Microsoft Graph upload mod desktop Word

**Status (23. december 2026):** Protokollen og det isolerede testværktøj er klar. Selve Fase 0-kørslen mod en rigtig Microsoft 365-tenant og Windows med installeret desktop Word er **ikke kørt** i dette miljø, fordi tenant, Entra-appregistrering og Word ikke er tilgængelige her. Mock-tests af værktøjets protokol er bestået, men de beviser ikke Microsoft Graphs garanti mod overskrivning.

**Hård gate:** `AUTO_UPLOAD_ALLOWED` i `crates/engine/src/microsoft.rs` er fortsat `false` (`UPLOAD_GUARANTEE_PROVEN = false`). Automatisk upload må ikke aktiveres på baggrund af en almindelig uploadtest eller mock-tests alene. Det kræver et dokumenteret og afprøvet resultat efter denne protokol samt et separat, gennemgået ændringssæt.

**Referencer:**

- `docs/word-live-collaboration-feasibility.md`, især afsnit 4.2 og 5.6–5.8.
- Værktøj: `crates/cloud/src/graph/probe.rs`, `crates/cloud/src/graph/probe/report.rs`, `crates/cloud/src/graph/probe/run.rs` og CLI-eksemplet `crates/cloud/examples/m365_upload_probe.rs` bag featuren `phase0-probe`.
- Officiel Graph-dokumentation og feltrapporter er listet i afsnit 9.

---

## 1. Formål og acceptkriterium

Fase 0 skal besvare om offentlige Microsoft Graph-API'er kan garantere, at en samtidig gemning fra desktop Word **aldrig overskrives eller forsvinder** som følge af Quills upload.

**Acceptkriterium:** En Word-gemning må aldrig forsvinde som følge af Quills upload. Hvis Graph ikke giver en dokumenteret og afprøvet atomisk betinget commit, er beslutningen **No-Go** for automatisk upload.

Testen skal mindst sammenligne:

1. `deferCommit: true` med eksplicit betinget commit.
2. Almindelig upload-session med `If-Match` ved oprettelsen (uden `deferCommit`), hvor sidste byte-range auto-committer.

For hver kørsel registreres HTTP-status, ETag, versions-id, uploadede/efterfølgende bytes (SHA-256), versionshistorik og observeret Word-adfærd.

---

## 2. Sikkerhed og forudsætninger

### 2.1 Sikkerhedsregler

- Brug **kun en disposabel testkopi** i en testtenant. Testen kan overskrive filen, hvis Graph ikke afviser en forældet version.
- Testværktøjet er isoleret bag featuren `phase0-probe`; normal build og normal app har ingen Graph-uploadmetode. Eksemplet kompileres kun med featuren.
- Log ind med device code i et **separat state-dir** (`--state-dir`), så Quills almindelige tokenfil ikke får `Files.ReadWrite`.
- Forventet scope for probe-login: `Files.ReadWrite offline_access` (delegated, public client, ingen client secret).
- Værktøjet skriver aldrig access-token, refresh-token eller den forudautoriserede `uploadUrl` i rapporten eller stdout. Upload-URL'er og `Authorization`-headere redigeres i traces.
- Testen må ikke bruges på produktionsdokumenter, og versionsgenopretning er kun en nødløsning, ikke et acceptgrundlag for garantien.

### 2.2 Testmiljø og præcise betingelser

Udfyld disse felter for hver kørsel (værktøjets JSON/Markdown-rapport udfylder de fleste automatisk):

| Betingelse | Krav / felt |
|---|---|
| Dato og tid (UTC) | Start/slut står i rapporten. |
| Tenant og kontotype | Testtenant; OneDrive Personal **eller** OneDrive for Business/SharePoint. |
| Entra-appregistrering | Public client til device code; client-id; delegated `Files.ReadWrite` og `offline_access`; eventuel admin-consent/Conditional Access noteres. |
| Windows-maskine | Windows 10/11, version/build; desktop Word-version (Hjælp > Om) og AutoSave-status (`on`/`off`). |
| Testfil | Disposabel `.docx`-kopi i OneDrive/SharePoint; filnavn, `driveId`, `itemId`, `webUrl`, `parentReference.path`. |
| Udgangspunkt | Baseline-ETag/cTag og SHA-256 før Word ændrer filen. |
| Testværktøj | Build/commit, `protocol`-felt i rapporten, `--mode` og `--commit-style`. |
| Word-observation | Hvor lang tid Word var åben, AutoSave, dialog/reload/reparation, og hvad næste Word-gemning gjorde. |
| Netværk | Eventuelle proxier, Graph-forsinkelser og gentagelser noteres. |

Hvis AutoSave er slået fra, skal brugeren gemme manuelt med Ctrl+S i Word ved hvert trin, og det skal fremgå af rapporten. Gentag gerne kørslen med den anden AutoSave-indstilling, hvis tenanten tillader det.

### 2.3 Byg og login

Kør fra repoets rod (Windows PowerShell eller en shell med Rust-værktøjskæden):

```text
cargo run -p wordcraft-cloud --features phase0-probe --example m365_upload_probe -- login --client-id <ENTRA_CLIENT_ID> --tenant <TENANT_OR_common> --state-dir <PROBE_STATE_DIR>
cargo run -p wordcraft-cloud --features phase0-probe --example m365_upload_probe -- help
```

Brug den viste kode på `https://microsoft.com/devicelogin`. Login skal give `Files.ReadWrite`; ellers afviser værktøjet at fortsætte med besked om at køre `login` igen.

### 2.4 Kørsel: deferred (primær kandidat)

OneDrive Personal (dokumenteret forældresti-form):

```text
cargo run -p wordcraft-cloud --features phase0-probe --example m365_upload_probe -- run ^
  --drive-id me --path "Documents/Quill Phase 0 test.docx" ^
  --mode deferred --commit-style personal-parent-put ^
  --state-dir <PROBE_STATE_DIR> --out <OUT_DIR> ^
  --client-id <ENTRA_CLIENT_ID> --tenant <TENANT_OR_common> ^
  --word-version "<WORD_VERSION>" --autosave on
```

PowerShell: brug backtick (`` ` ``) i stedet for `^` til linjefortsættelse.

OneDrive for Business/SharePoint (eksplicit zero-length POST):

```text
cargo run -p wordcraft-cloud --features phase0-probe --example m365_upload_probe -- run ^
  --drive-id <DRIVE_ID> --item-id <ITEM_ID> ^
  --mode deferred --commit-style business-post ^
  --state-dir <PROBE_STATE_DIR> --out <OUT_DIR> ^
  --client-id <ENTRA_CLIENT_ID> --tenant <TENANT_OR_common> ^
  --word-version "<WORD_VERSION>" --autosave on
```

Værktøjet sender den dokumenterede zero-length POST uden `If-Match` for `business-post`, fordi Microsofts offentlige eksempel ikke dokumenterer en betinget header på dette kald. Et `412` på commit kan derfor ikke forventes for Business/SharePoint; resultatet skal dokumenteres og vurderes manuelt som No-Go, medmindre Microsoft har en dokumenteret garanti.

Den afledte `personal-parent-put`-URL afkoder Graph-returnerede procent-escapes én gang og genkoder hvert segment, så mellemrum og ikke-ASCII tegn ikke dobbelt-encodes.

### 2.5 Kørsel: simple (sammenligning)

```text
cargo run -p wordcraft-cloud --features phase0-probe --example m365_upload_probe -- run ^
  --drive-id me --path "Documents/Quill Phase 0 test2.docx" ^
  --mode simple ^
  --state-dir <PROBE_STATE_DIR> --out <OUT_DIR> ^
  --client-id <ENTRA_CLIENT_ID> --tenant <TENANT_OR_common> ^
  --word-version "<WORD_VERSION>" --autosave on
```

Brug en frisk testkopi (eller gendan kopien) mellem hver kørsel, så baseline og versionshistorik ikke blandes sammen.

---

## 3. Præcise testtrin og forventede Graph-kald

Værktøjet udfører trinnene interaktivt. Ved hver Word-gemning skal brugeren tilføje det viste afsnit i den **samme** online fil i desktop Word og gemme, mens Word fortsat er åben.

Hvis den nye upload-session i Trin 4 afvises (fx med `412`), eller hvis session-oprettelsen fejler, skriver værktøjet en afbrudt rapport med HTTP-trace, baseline/efter-Word-metadata, versionshistorik før og en konservativ No-Go-vurdering, før det afslutter med fejl. Den afbrudte rapport ændrer ikke `AUTO_UPLOAD_ALLOWED`.

### Trin 1 – Baseline og første Word-gemning (scenarie A)

1. Værktøjet læser metadata og henter baseline (ETag `E0`, cTag, størrelse, SHA-256) og gemmer `baseline-before-word.docx`.
2. Brugeren åbner filen i desktop Word, tilføjer markøren `WORD-PROBE-SAVE-1-…` og gemmer. Word-gemningen giver `E1`.
3. Værktøjet bekræfter, at både bytes (SHA-256) og ETag er ændret, og gemmer `after-word-save.docx`.

**Forventet Graph-kald:**

```http
GET /v1.0/drives/{driveId}/items/{itemId}?$select=id,name,size,eTag,cTag,webUrl,lastModifiedDateTime,createdDateTime,file,folder,parentReference
Authorization: Bearer <redacted>
```

```http
GET /v1.0/drives/{driveId}/items/{itemId}/content
Authorization: Bearer <redacted>
```

Download følger Graph `302` til den forudautoriserede download-URL uden at sende bearer-tokenet med. `GraphClient::download_item` kontrollerer metadata før/efter og størrelse.

### Trin 2 – Forsøg med forældet ETag før ny session (scenarie A)

Værktøjet forsøger at oprette en upload-session med den gamle baseline-ETag `E0`, selv om Word nu har gemt `E1`:

```http
POST /v1.0/drives/{driveId}/items/{itemId}/createUploadSession
Authorization: Bearer <redacted>
Content-Type: application/json
If-Match: "<E0>"

{ "item": { "@microsoft.graph.conflictBehavior": "replace" }, "deferCommit": true }
```

(Body uden `deferCommit` i `simple`-tilstand.)

| Forventning | Betydning |
|---|---|
| `412 Precondition Failed` (typisk `resourceModified`) | Sessionen blev afvist ved oprettelsen; intet er uploadet eller ændret. |
| `200 OK` med `uploadUrl` | Uventet: forældet ETag blev ikke afvist. Værktøjet annullerer sessionen med `DELETE {uploadUrl}` og registrerer det som No-Go-fund. |

### Trin 3 – Ny upload-session bundet til `E1`

Værktøjet opretter en ny session med `If-Match: E1`:

```http
POST /v1.0/drives/{driveId}/items/{itemId}/createUploadSession
Authorization: Bearer <redacted>
Content-Type: application/json
If-Match: "<E1>"

{ "item": { "@microsoft.graph.conflictBehavior": "replace" }, "deferCommit": true }
```

Svar forventes `200 OK` med `uploadUrl` og `expirationDateTime`. `uploadUrl` er hemmelig/forudautoriseret og skrives ikke i rapporten.

Ved `simple` udelades `deferCommit`, så sidste byte-range auto-committer.

### Trin 4 – Word gemmer mellem session-oprettelse og commit (scenarie B/C)

Mens sessionen er åben, men **før** værktøjet uploader bytes eller committer, tilføjer brugeren i Word markøren `WORD-PROBE-SAVE-2-…` og gemmer. Det giver `E2`.

Værktøjet bekræfter, at bytes/ETag er ændret fra `E1` til `E2`, og gemmer `word-mid-session.docx`. Først derefter uploades testværktøjets egen ændring (genereret som `tool-upload.docx` eller angivet med `--local-file`), som er byte-forskellig fra både baseline og Words to versioner.

### Trin 5 – Upload af bytes

Værktøjet uploader hele filen som ét byte-range (under 60 MiB, som Graph kræver for ét PUT):

```http
PUT {uploadUrl}
Content-Type: application/octet-stream
Content-Range: bytes 0-{n-1}/{n}

<hele den ændrede DOCX>
```

**Ingen `Authorization`-header** til `uploadUrl`. Det verificeres i mock-tests og skal også kontrolleres i rapportens request-headere.

| Tilstand | Forventet svar | Betydning |
|---|---|---|
| `deferred` | `202 Accepted` med `expirationDateTime`/`nextExpectedRanges` | Bytes ligger i sessionen, men filen er **ikke** publiceret endnu. `E2`/Word-bytes skal stadig være gældende. |
| `simple` | `200 OK` eller `201 Created` med driveItem-metadata | Sidste byte-range auto-committer. Hvis Graph ikke husker `If-Match` fra oprettelsen, overskrives `E2` her. |

### Trin 6 – Eksplicit commit (kun deferred)

#### 6a. OneDrive Personal: `personal-parent-put`

Den dokumenterede eksplicitte commit-form fra Microsofts `createUploadSession`-eksempel:

```http
PUT /v1.0/me/drive/root:/{path_to_parent}
Authorization: Bearer <redacted>
Content-Type: application/json
If-Match: "<E1>"

{
  "name": "<filnavn>",
  "@microsoft.graph.conflictBehavior": "replace",
  "@microsoft.graph.sourceUrl": "{uploadUrl}"
}
```

Denne `sourceUrl`-form til filupload er dokumenteret for OneDrive Personal. For OneDrive for Business/SharePoint understøtter Microsoft ifølge `driveItem`-dokumentationen ikke `@microsoft.graph.sourceUrl` til filupload; brug `business-post` i afsnit 6b i stedet. Værktøjet afleder commit-URL'en `/v1.0/drives/{driveId}/root:/{path_to_parent}` fra Graph' `parentReference.path` (eller `/v1.0/me/drive/root:/{path_to_parent}`, når drive-id er `me`); for Business/SharePoint er denne afledning ikke en dokumenteret garanti. Hvis Graph ikke returnerer `parentReference.path`, kan værktøjet ikke aflede commit-URL'en og registrerer det som No-Go. `@microsoft.graph.sourceUrl` er den forudautoriserede upload-URL; den redigeres i rapporten. `E1` er sessionens oprindelige ETag, mens serverens aktuelle version er `E2`.

#### 6b. OneDrive for Business/SharePoint: `business-post`

```http
POST {uploadUrl}

<zero-length body>
```

Microsofts offentlige eksempel på eksplicit completion for Business/SharePoint er en zero-length `POST` til `uploadUrl` uden betinget header; `@microsoft.graph.sourceUrl` er ifølge `driveItem`-dokumentationen ikke understøttet til filupload i OneDrive for Business/SharePoint. Værktøjet sender derfor den publicerede form uden `If-Match` og registrerer HTTP-status, ETag og efterkontrollen, så en eventuel overskrivning fremgår af rapporten.

**Vigtigt om garanti:** Microsofts dokumentation beskriver `If-Match` på `createUploadSession`, og at en manglende overensstemmelse giver `412` **på session-oprettelsen**. Den garanterer ikke, at den oprindelige ETag huskes og atomisk kontrolleres igen ved deferred commit. Derfor skal både HTTP-svaret og den faktiske efterkontrol af filen dokumenteres.

### Trin 7 – Efterkontrol, versionshistorik og Word-adfærd

1. Værktøjet henter metadata og indhold efter forsøget og gemmer `after-attempt.docx` samt SHA-256 (`E3`).
2. Det sammenligner:
   - `after_hash == word_mid_hash` → Words gemning er stadig gældende.
   - `after_hash == tool_hash` → testværktøjets bytes er nu gældende; Words gemning er overskrevet (medmindre den kan findes i versionshistorikken).
   - Ellers → uafklaret; behandles som No-Go.
3. Versionshistorik før og efter upload hentes:

```http
GET /v1.0/drives/{driveId}/items/{itemId}/versions
Authorization: Bearer <redacted>
```

Eksempel på svarfelter, som rapporten gemmer: `value[].id`, `value[].lastModifiedDateTime`, `value[].size`. Versions-id'er er ikke hemmelige. Hvis kaldet fejler (fx 403/404), registreres status og fejl; det kan ikke erstatte efterkontrollen.

4. Brugeren beskriver Word-adfærden i værktøjet: viste Word en dialog, genindlæste det filen, krævede det reparation, skete der intet synligt, og hvad skete der ved næste Word-gemning? AutoSave-status og tidspunkt noteres.

### Trin 8 – OOXML/Word-roundtrip og detektion (separat del af Fase 0)

Disse testpunkter fra feasibility-afsnit 4.2 skal også bestås før en samlet Fase 0-Go:

| Test | Præcise betingelser | Forventet resultat | Resultat |
|---|---|---|---|
| OOXML-roundtrip i Word | Test-DOCX med OMML-ligning, kommentar, tracked changes, styles, billede, tabel, header/footer, fodnote og custom XML: åbn i Word, gem, åbn i Quill, gem, åbn igen i Word. | Ingen reparationsdialog; ligning, kommentarer, revisioner og ukendte dele bevaret; Quill fejler synligt (`opaque_loss`) frem for at tabe dele. | `[udfyldes ved rigtig kørsel]` |
| Quill mod Word-gemte filer | Åbn Word-gemte filer (inkl. kendte svære filer) i Quills DOCX-læser/skriver. | Ingen stille tab; urørte dele bevares eller afvises synligt. | `[udfyldes ved rigtig kørsel]` |
| Word mod Quill-upload | Upload en Quill-genereret DOCX til kopien, mens Word har den åben; åbn/luk/gem i Word. | Word indlæser eller viser dialog uden datatab/reparation; Word-adfærd dokumenteres. | `[udfyldes ved rigtig kørsel]` |
| Latens og detektion | Mål tid fra Word-gemning til Quill ser metadata/delta, og fra Quill-upload til Word ser ændringen. | Realistisk forventning dokumenteret; ikke kaldt "live". | `[udfyldes ved rigtig kørsel]` |

---

## 4. Resultatskemaer til den rigtige kørsel

Værktøjet skriver en JSON- og Markdown-rapport pr. kørsel (`m365-upload-probe-<mode>-<tid>.json/.md`) med alle traces, redigerede request/response-bodyer, ETag, versions-id, hashes og vurdering. Rapporten skal vedhæftes gate-dokumentet.

### 4.1 Sammenligning af upload-mekanismer

| Mekanisme | Testbetingelse | `createUploadSession` med gammel ETag | Word gemmer mellem session og commit | HTTP-status ved upload/commit | ETag/versions-id efter | Er Word-gemningen gældende? | Overskrevet? | Beslutning |
|---|---|---|---|---|---|---|---|---|
| `deferCommit: true` + `personal-parent-put` | OneDrive Personal, `If-Match: E1` ved oprettelse, `E2` midt i session | Forventet `412`; faktisk: `[ ]` | Ja, `E2` | PUT forventet `202`; commit forventet `412`; faktisk: `[ ]` | ETag `[ ]`, versions-id `[ ]` | Ja/Nej: `[ ]` | Ja/Nej: `[ ]` | `[ ]` |
| `deferCommit: true` + `business-post` | Business/SharePoint, dokumenteret zero-length POST uden `If-Match` | Forventet `412`; faktisk: `[ ]` | Ja, `E2` | PUT `202`; POST faktisk: `[ ]` | `[ ]` | `[ ]` | `[ ]` | `[ ]` |
| Almindelig session med `If-Match` ved oprettelsen | `simple`; Word gemmer `E2` mellem oprettelse og sidste byte-range | Forventet `412`; faktisk: `[ ]` | Ja, `E2` | PUT auto-commit faktisk: `[ ]` | `[ ]` | `[ ]` | `[ ]` | `[ ]` |

### 4.2 Versionshistorik

| Kørsel | Versions-id før upload | Versions-id efter upload | Indeholder historikken Words `E2`-gemning? | Kan Word-versionen gendannes? | Bemærkning |
|---|---|---|---|---|---|
| deferred / personal-parent-put | `[ ]` | `[ ]` | `[ ]` | `[ ]` | `[ ]` |
| deferred / business-post | `[ ]` | `[ ]` | `[ ]` | `[ ]` | `[ ]` |
| simple | `[ ]` | `[ ]` | `[ ]` | `[ ]` | `[ ]` |

Versionsgenopretning er kun en nødløsning. Selv hvis en overskrevet Word-version kan gendannes, er det **ikke** et acceptgrundlag for automatisk upload.

### 4.3 Word-adfærd

| Observation | deferred | simple |
|---|---|---|
| Word-version og AutoSave | `[ ]` | `[ ]` |
| Reaktion efter Quill-upload/commit (auto-reload/dialog/intet) | `[ ]` | `[ ]` |
| Reaktion ved næste Word-gemning | `[ ]` | `[ ]` |
| Reparationsdialog eller datatab | `[ ]` | `[ ]` |
| Målt latens og eventuelle gentagelser | `[ ]` | `[ ]` |

---

## 5. Kan en samtidig gemning blive overskrevet?

Risikoen er forskellig for de to mekanismer:

- **Almindelig upload-session med `If-Match` ved oprettelsen:** `If-Match` kontrolleres ved oprettelsen af sessionen. Microsofts dokumentation siger ikke, at betingelsen huskes og kontrolleres igen, når sidste byte-range auto-committer. En Word-gemning mellem de to tidspunkter kan derfor blive overskrevet af den allerede oprettede session. Mock-testen demonstrerer netop dette scenarie; den rigtige tenant skal afgøre, om Graph reelt afviser eller overskriver.
- **`deferCommit: true` med eksplicit betinget commit:** Final byte-range publicerer ikke filen, så commit-kaldet er det afgørende tidspunkt. For OneDrive Personal viser Microsofts eksempel en metadata-PUT med `@microsoft.graph.sourceUrl` og `If-Match`; for OneDrive for Business/SharePoint viser eksemplet en zero-length `POST` uden dokumenteret betinget header, og `@microsoft.graph.sourceUrl` er ikke understøttet til filupload der. Microsofts offentlige kontrakt garanterer ikke udtrykkeligt, at den endelige `If-Match` evalueres atomisk umiddelbart før erstatning, eller at et `412` beviser, at destinationen ikke blev ændret. Feltrapporter fra 2026 har desuden set forskellige svar (`400 invalidRequest`, `412`, `404 itemNotFound`) på OneDrive Personal. Det skal derfor afprøves konkret i tenanten, og selv et `412` i én kørsel kræver en dokumenteret garanti og manuel vurdering.

Hvis testen viser, at Words `E2`-bytes ikke længere er gældende efter forsøget, eller at svaret er tvetydigt (fx netværksfejl efter commit uden sikkert svar), er risikoen for overskrivning til stede, og automatisk upload er **No-Go**.

---

## 6. Go/No-Go-beslutning

### 6.1 Aktuel beslutning

**Status før rigtig kørsel: AFVENTER – automatisk upload er ikke tilladt.**

- `UPLOAD_GUARANTEE_PROVEN = false`
- `AUTO_UPLOAD_ALLOWED = false`
- Mock-tests og en vellykket normal uploadtest er **ikke** bevis for garantien.

### 6.2 Go-kriterier (alle skal være opfyldt)

1. Testen er kørt i en rigtig Microsoft 365-testtenant med Windows og almindelig installeret desktop Word, efter denne protokol, med rapport og miljøoplysninger.
2. En Word-gemning før session-oprettelsen giver afvisning af den forældede session med `412` (eller tilsvarende dokumenteret afvisning).
3. En Word-gemning mellem session-oprettelse og commit afvises med `412` for den valgte mekanisme, og efterkontrollen viser, at Words version stadig er gældende og ikke er overskrevet.
4. Den valgte Graph-mekanisme har en **dokumenteret garanti** mod overskrivning ved samtidig ændring – ikke kun et enkelt observeret svar. Hvis garantien kun findes på `createUploadSession`, eller hvis eksplicit commit ikke er dokumenteret atomisk, er kriteriet ikke opfyldt.
5. Versionshistorik, Word-adfærd og OOXML/OMML-, kommentar-, tracked-changes- og Word-roundtrip-testene i afsnit 3 er kontrolleret uden datatab eller reparationsdialoger.
6. En reviewer har gennemgået rapporten og underskrevet beslutningen. `AUTO_UPLOAD_ALLOWED` ændres først i et separat, gennemgået ændringssæt – aldrig som del af testværktøjet.

### 6.3 No-Go-triggere (mindst én er nok)

- Word-gemningen `E2` bliver overskrevet, eller efterkontrollen kan ikke bekræfte, at Words bytes stadig er gældende.
- Forældet session eller midt-i-session-gemning afvises ikke med en dokumenteret, entydig betinget afvisning (fx kun `200/201`, `404`, `400` eller uafklaret netværkssvar).
- Microsoft Graph giver ingen dokumenteret garanti for atomisk betinget commit ved det valgte tidspunkt.
- Word viser reparationsdialog, taber OMML/kommentarer/tracked changes eller ændrer filen uventet.
- Testen er kun kørt som normal uploadtest uden Word-gemning midt i sessionen.

### 6.4 Underskrift af gate-rapport

| Felt | Værdi |
|---|---|
| Testdato (UTC) | `[udfyldes]` |
| Tester | `[udfyldes]` |
| Reviewer | `[udfyldes]` |
| Tenant/kontotype | `[udfyldes]` |
| Word-version/AutoSave | `[udfyldes]` |
| Rapportstier (JSON/MD) | `[udfyldes]` |
| Valgt mekanisme (hvis Go) | `[udfyldes]` |
| Beslutning | `[Go / No-Go]` |
| Betingelser for eventuel Go | `[udfyldes]` |

Ved **Go** skal en opfølgende ændring ændre gaten bevidst og dokumentere, hvorfor garantien er tilstrækkelig. Ved **No-Go** forbliver `AUTO_UPLOAD_ALLOWED = false`, og Quill kan fortsat tilbyde lokal sammenligning, merge, snapshots, konfliktvisning og manuel eksport/konfliktkopi uden at skrive til den åbne remote fil.

---

## 7. Hvad værktøjet automatisk vurderer

Værktøjets `assess`-funktion er bevidst konservativ og sætter altid `autoUploadAllowed: false`:

| Observation | Vurdering |
|---|---|
| `tool_hash` er gældende efter forsøget, og `word_mid_hash` er ikke | `no-go-overwrite-observed` |
| Forældet session blev ikke afvist med `412` | `no-go-stale-session-not-rejected` |
| Word-gemning midt i sessionen blev ikke afvist med `412` | `no-go-mid-session-not-rejected` |
| Efterkontrollen kan ikke bekræfte Words version | `no-go-word-save-not-preserved` |
| Alle tre observationer er positive | `candidate-for-manual-go-review` – stadig ikke Go, og gaten forbliver låst |

Et `candidate-for-manual-go-review` er kun et signal om, at den konkrete kørsel så lovende ud. Det erstatter ikke dokumentationskravet, Word-/OOXML-testene eller den manuelle gate-beslutning.

---

## 8. Krav til den rigtige Windows/Microsoft 365-test

Følgende kan ikke verificeres i Linux-/mock-miljøet og skal udføres manuelt på Windows med desktop Word:

- En rigtig Microsoft 365-tenant med Entra-appregistrering, public client/device code og delegated `Files.ReadWrite`.
- Word desktop med AutoSave og reaktion på ekstern upload/commit (reload, dialog, konflikt, reparation, næste gem).
- Om OneDrive Personal eller OneDrive for Business/SharePoint accepterer den valgte eksplicitte commit-form, og hvilke HTTP-statuskoder/error-koder den returnerer.
- Om `If-Match` reelt afviser en samtidig Word-gemning ved commit, og om Word-versionen forbliver gældende og findes i versionshistorikken.
- OOXML/OMML-roundtrip i rigtig Word og latens/detektion.

Mock-testene i `crates/cloud/src/graph/probe_tests.rs` dækker derimod værktøjets egen protokol: 412 ved forældet session, deferred `202` + betinget commit, simpel auto-commit, redigering af upload-URL/token, den konservative vurderingslogik samt hele run-flowet og rapportskrivningen mod en mock-server (forældet session, Word-gemning midt i sessionen, commit i både deferred- og simple-tilstand, JSON/Markdown-rapport og afbrudt session-oprettelse). De er ikke bevis for Microsoft Graphs adfærd.

---

## 9. Kilder

Officiel Microsoft-dokumentation (besøgt 23. december 2026):

- [driveItem: createUploadSession (Graph v1.0)](https://learn.microsoft.com/en-us/graph/api/driveitem-createuploadsession?view=graph-rest-1.0): `If-Match` på session-oprettelsen, `deferCommit`, byte-range-krav, automatisk commit, eksplicit completion for Personal (sourceUrl-PUT) og Business/SharePoint (zero-length POST), fejlsvar.
- [driveItem resource type](https://learn.microsoft.com/en-us/graph/api/resources/driveitem): `@microsoft.graph.sourceUrl` og bemærkningen om, at sourceUrl-filupload ikke er understøttet i OneDrive for Business/SharePoint.
- [driveItem: list versions](https://learn.microsoft.com/en-us/graph/api/driveitem-list-versions?view=graph-rest-1.0): versionshistorikkens felter.
- [Microsoft Graph error responses](https://learn.microsoft.com/en-us/graph/errors): `412 Precondition Failed` og fejlformat.

Feltrapporter/diskussion (Microsoft Q&A, 2026 – ikke officiel kontrakt, men baggrund for at teste eksplicit):

- [Microsoft Graph OneDrive Personal — Conditional Commit Clarification](https://learn.microsoft.com/en-us/answers/questions/6063355/microsoft-graph-onedrive-personal-conditional-comm)
- [Personal OneDrive: final If-Match semantics for updating an existing driveItem by ID](https://learn.microsoft.com/en-us/answers/questions/6064574/personal-onedrive-final-if-match-semantics-for-upd)
- [OneDrive Personal: supported atomic conditional replacement of an existing workbook](https://learn.microsoft.com/en-us/answers/questions/6078939/onedrive-personal-supported-atomic-conditional-rep)
- [OneDrive Personal upload session: does If-Match remain a commit precondition?](https://learn.microsoft.com/en-us/answers/questions/6008198/onedrive-personal-upload-session-does-if-match-rem)
