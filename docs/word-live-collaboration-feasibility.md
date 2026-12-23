# Live-samarbejde mellem Quill og Microsoft Word: teknisk feasibility og implementeringsplan

**Status:** Opdateret 23. december 2026 på branch `gap-5-tracking-edge-cases`. Rapporten er baseret på Microsofts offentlige dokumentation og Quills kodebase. Go/No-Go-gaten for automatisk upload fastholdes: den er **ikke** bevist, fordi en rigtig Microsoft 365-tenant, Entra-appregistrering og Windows med almindelig desktop Word ikke har været tilgængelig i dette miljø. Fase 1 (tre-vejs-merge, versionssammenligning, snapshots og konfliktregistrering) og den lokale del af Fase 2 (statusmodel, historik, konfliktløsningskommandoer og status i statuslinjen) er implementeret og testet uden automatisk upload; Graph/OAuth-transporten og den fulde Microsoft 365-brugerflade mangler stadig. Fase 0 og Fase 3 er ikke kørt.

**Kort konklusion:** Quill kan **ikke** deltage som ekstern editor i samme live coauthoring-session som almindelig desktop Word gennem nogen offentlig, dokumenteret Microsoft-integration. Den strenge accepttest, hvor begge parter redigerer samtidig og ser hinandens ændringer live i samme session, kan derfor ikke opfyldes med de offentlige API'er. Den realistiske vej med offentlige API'er er en **konfliktbeskyttet, nært-samtidig filsynkronisering** mod OneDrive/SharePoint via Microsoft Graph med tre-vejs OOXML-merge, snapshots og tydelig status. Den vej kræver ingen add-ins eller indstillingsændringer hos Word-brugeren, men den er ikke Words live-session. Automatisk upload må ikke aktiveres, før en fase 0-test med rigtig desktop Word har bevist upload-garantien; indtil da kan Quill sammenligne, flette lokalt og registrere konflikter uden at overskrive Words fil.

## 1. Svar på de fem spørgsmål

| # | Spørgsmål | Svar |
|---|---|---|
| 1 | Kan Quill deltage som ekstern editor i samme live-session som desktop Word? | **Nej, ikke via offentlige API'er.** Microsoft dokumenterer ingen protokol eller API, hvor en ekstern editor kan åbne, låse, modtage deltaer og sende ændringer i desktop Words coauthoring-session. WOPI/CSPP er en filhost-protokol for Office for the web; Graph er en fil-API; MS-FSSHTTP/Cobalt er en ældre SharePoint-specifikation; CSPP Plus' coauthoring-tjenester (OCS/RTC) er Microsoft-interne. |
| 2 | Kan det gøres uden ændringer hos Word-brugeren? | **Nej til live-sessionen. Ja til filsyncsvejen:** Word-brugeren skal ikke installere plugins eller add-ins og ikke ændre Word-indstillinger; vedkommende åbner blot DOCX-filen i OneDrive/SharePoint med sin normale Microsoft 365-konto. Det forudsætter Microsoft 365-adgang og at filen faktisk ligger i OneDrive/SharePoint. Hvor hurtigt Word gemmer, afhænger af brugerens AutoSave-opsætning. |
| 3 | Hvilke officielle Microsoft-API'er understøtter det? | **Ingen understøtter live-peer-deltagelse.** De officielle flader, der er relevante, er WOPI/CSPP (Office for the web som klient mod en WOPI-host), CSPP Plus (WOPI+-coauthoring for kvalificerede storage-partnere), Microsoft Graph/OneDrive/SharePoint (filer, ETag, upload-sessioner, versioner, delta, notifikationer), SharePoint Embedded/Office URI schemes (starte Office på en fil) og Office.js/Word.Coauthoring (kun kode inde i en Word add-in). Se afsnit 2. |
| 4 | Hvilke begrænsninger er der? | Ingen live edit-stream, ingen live markør, ingen live presence fra Word, ingen range-operationer eller merge-API i Graph. WOPI-host får kun hele filer via `PutFile`, for Word for the web typisk hvert 30. sekund. CSPP Plus er en selektiv, betalt partnerordning med omfattende krav; OCS/RTC er interne. Graph-notifikationer har gennemsnit under 1 minut og maksimalt 6 timers forsinkelse og kræver en offentlig webhook. Upload-sessioner har dokumenterede størrelses- og chunk-krav; ETag-betingelsen på session-oprettelse er ikke det samme som en garanti for en atomisk sammenligning ved sidste commit. Versioner er hele filversioner, ikke pr. tastetryk. Graph eksponerer ikke Word-kommentarer eller ændringssporing som separate API'er. Se afsnit 2 og 3. |
| 5 | Hvad kræver det af Quills DOCX- og dokumentarkitektur? | Stabile id'er pr. afsnit/objekt, en konservativ modelbaseret tre-vejs-merge, et pakkeniveau-baseline der bevarer urørte OPC-dele byte for byte, atomar behandling af OMML-ligninger (den indlæste `math.omml`-streng bevares for urørte ligninger; redigerede ligninger skrives som gyldig OMML; Words oprindelige XML-bytes kræver separat rå kildesporing), bevarelse og konfliktregler for kommentarer og ændringssporing, en synkroniseringsstate med snapshots/versioner samt UI-status og konfliktvisning. Quills eksisterende dokumentmodel, DOCX-læser/skriver og review-kommandoer genbruges; der tilføjes ingen generisk samarbejdsmotor. Se afsnit 5. |

## 2. Officielle integrationsmuligheder

### 2.1 WOPI og Cloud Storage Partner Program (CSPP)

WOPI er en REST-protokol, hvor Microsoft 365 for the web er **WOPI-klient**, og en cloud-udbyder er **WOPI-host**. Host'en ejer filerne og stiller operationer som `CheckFileInfo`, `GetFile`, `PutFile` og låse til rådighed; Office for the web henter og gemmer filindhold. Dokumentationen beskriver, at Microsoft 365 for the web kun kalder `PutFile` periodisk med hele dokumentets indhold: for Word hvert 30. sekund, hvis dokumentet er ændret, og ellers ikke før næste ændring. Host'en modtager altså hele filsnapshots, ikke en live edit-stream, og kan ikke læse Words interne coauthoring-deltaer eller live markører gennem WOPI.

CSPP er for **uafhængige softwareleverandører, hvis forretning er cloud storage**, ikke direkte for Microsoft 365-kunder. En deltager skal levere en SaaS-lagringsplatform med egne WOPI-host-domæner, egne identitetskontroller, kunder uden for egen organisation og fuld WOPI-understøttelse af Word, Excel og PowerPoint for the web, selv hvis produktet kun viser en delmængde. Microsoft skriver udtrykkeligt, at host'en selv er ansvarlig for konflikter fra applikationer uden for Microsoft 365 for the web, og at man ikke behøver implementere MS-FSSHTTP/Cobalt for at integrere med Office for the web.

For Quill betyder det:

- Quill kan ikke bruge WOPI til at lade desktop Word og Quill dele en live-session.
- Hvis Quill skulle være WOPI-host, ville det være en cloud-lagringsudbyderrolle, hvor redigeringen stadig foregår i Microsoft 365 for the web — ikke i Quill. Det løser ikke Quills egen editor som peer.
- WOPI-dokumentationen beskriver Office for the web og Microsoft 365 for mobile som WOPI-klienter; den beskriver ikke almindelig desktop Word som en WOPI-klient i denne model.

Kilder: [WOPI REST API](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/rest/), [CSPP-integration med Office for the web](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/online/overview), [coauthoring i Microsoft 365 for the web](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/online/scenarios/coauth), [host page og iframe](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/online/hostpage).

### 2.2 CSPP Plus og WOPI-udvidelser til coauthoring

CSPP Plus er en betalt programtier for "a very limited set of highly qualified partners". Kravene omfatter blandt andet medlemskab af det grundlæggende CSPP, et ikke-refunderbart indgangsgebyr, ansvars-, cyber- og E&O-forsikring samt Microsoft 365 App Certification inklusive ISO-27001. Fordelen er coauthoring i Word, Excel og PowerPoint for både Office for the web, Office Desktop og Microsoft 365 for mobile. Host-kvalitetskravene er høje: 99,95 % pålidelighed pr. API, under 1,5 sekunds responstid ved 95-percentilen for faste coauthoring-API'er og under 2 sekunder for chunk-API'er.

Coauthoring-infrastrukturen består ifølge Microsoft af **Office Collaboration Service (OCS)** og **Real Time Channel (RTC)**, og dokumentationen kalder dem "used internally within the Microsoft environment". OCS kan samle og flette ændringer fra flere brugere og gemme dem til host'en med jævne mellemrum; RTC accelererer ændringer og formidler presence og markørpositioner mellem deltagere. Klienter starter med at tale med host'en og skifter derefter til OCS, når realtidssamarbejde er nødvendigt. Microsoft offentliggør ikke OCS/RTC som en protokol, en ekstern editor kan implementere, og der er ingen dokumenteret onboarding af tredjepartseditorer som deltagere i sessionen. Host'en ser fortsat kun de akkumulerede helhedsopdateringer, som Microsoft vælger at gemme; for desktop er en fast gemmekadence som webversionens 30 sekunder ikke dokumenteret i de gennemgåede sider.

CSPP Plus er derfor hverken en praktisk vej for Quill eller en API-flade, der gør Quill til coauthoring-peer. Det er en partnerordning for lagringsudbydere, hvor Microsofts egne Office-klienter står for redigeringen.

Kilder: [CSPP Plus-overblik](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/plus/overview), [WOPI-udvidelser til coauthoring](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/plus/coauthoring/coauthoring-protocol-about), [host-kvalitetskrav](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/plus/host-quality-reqs), [OCS og RTC](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/plus/services).

### 2.3 Microsoft Graph, OneDrive og SharePoint

Microsoft Graph eksponerer filer som `driveItem`-ressourcer på OneDrive og SharePoint. De relevante operationer er metadata og ETag, download af indhold, upload (enkelt request eller upload-session), liste og hente versioner, delta-query for ændringer samt change notifications. `driveItem` kan opdateres metadata-mæssigt med `If-Match`, og Graph returnerer `412 Precondition Failed`, hvis ETag ikke passer. Upload af en eksisterende fil via upload-session kan oprettes med `If-Match` (eller `If-None-Match`), og Graph dokumenterer `412` ved mismatch. Chunks i en upload-session skal være under 60 MiB, og hvis filen deles i flere ranges, skal hver range være et multiplum af 320 KiB; filer over 10 MiB anbefales uploadet med resumable session, typisk i 5–10 MiB-stykker. Ved fejl kan en eksisterende session committes eksplicit med metadata-`PUT`, `@microsoft.graph.sourceUrl` og `If-Match`; om denne eksplicitte commit kan bruges som en atomisk betingelse ved opdatering af en eksisterende fil, skal afprøves i fase 0, fordi den almindelige dokumentation kun garanterer ETag-kontrollen ved sessionens oprettelse.

Det centrale er, hvad Graph **ikke** tilbyder:

- Ingen live Word-session, ingen abonnementsstream af tekstændringer, ingen range-baserede redigeringsoperationer og ingen merge-API for Word-dokumenter.
- Ingen live presence eller markørplacering for Word-brugere. `lastModifiedBy` og `lastModifiedDateTime` fortæller først hvem der ændrede filen, når en gemt version foreligger.
- Ingen Word-indholds-API til kommentarer, ændringssporing, felter eller OMML. De data findes i DOCX-pakken eller inde i Word via Office.js; Graph flytter hele filen.
- Versioner er gemte filversioner. Om der oprettes en ny version ved hver redigering, hver gemning, manuelt eller aldrig, afhænger af tjenesten og administrationen, og historikken har begrænset levetid efter administratorindstillinger. OneDrive bevarer ikke nødvendigvis alle metadata for tidligere versioner.

Change notifications for `driveItem` har ifølge Microsoft en gennemsnitlig leveringstid under 1 minut og en maksimal leveringstid på 6 timer. For OneDrive for work/school kan der kun abonneres på rodmappen; for OneDrive personal kan der abonneres på en vilkårlig mappehierarki. Et abonnement lever maksimalt 42.300 minutter (knap 30 dage), og webhooks kræver et offentligt HTTPS-endpoint og svar inden for få sekunder. En desktop-Quill kan derfor ikke modtage webhooks direkte uden en offentlig relay; polling af metadata med `If-None-Match` og periodisk delta er den eneste selvstændige løsning uden ekstra serverdrift. Notifikationer er heller ikke garanteret leveret eller rettidige, så de kan kun være en acceleration oven på polling/delta.

Kilder: [OneDrive Graph-ressourcer](https://learn.microsoft.com/en-us/graph/api/resources/onedrive), [createUploadSession](https://learn.microsoft.com/en-us/graph/api/driveitem-createuploadsession?view=graph-rest-1.0), [update driveItem](https://learn.microsoft.com/en-us/graph/api/driveitem-update?view=graph-rest-1.0), [delta](https://learn.microsoft.com/en-us/graph/api/driveitem-delta?view=graph-rest-1.0), [list versions](https://learn.microsoft.com/en-us/graph/api/driveitem-list-versions?view=graph-rest-1.0), [change notifications](https://learn.microsoft.com/en-us/graph/change-notifications-overview).

### 2.4 MS-FSSHTTP/Cobalt

MS-FSSHTTP (File Synchronization via SOAP over HTTP), også kaldet Cobalt, indeholder en offentlig protokolspecifikation med en `JoinCoauthoring`-operation: serveren tager et shared lock, tilføjer klientens `ClientID` til filens coauthoring-tracker og returnerer `CoauthStatus` (`Alone` eller `Coauthoring`). Protokollen beskriver også partitioner, ændringer og låse.

Det er dog ikke en understøttet integrationsvej til aktuel Microsoft 365-coauthoring på OneDrive/SharePoint:

- Specifikationens "Product Behavior" lister Office 2010–2024 og SharePoint Server 2010–Subscription Edition samt ældre SharePoint- og Windows-produkter. Den nævner ikke Microsoft 365 som onboarding-mål for eksterne editorer.
- Microsofts WOPI-dokumentation siger, at en Office for the web-host ikke behøver implementere Cobalt, og henviser i stedet til WOPI/REST.
- Protokollen forudsætter en protokolserver, der accepterer coauthoring-subrequests og deler filen i partitioner. Der er ingen dokumenteret adgang til at bruge den som ekstern klient mod Microsofts OneDrive/SharePoint-coauthoring-tjeneste.

Quill bør derfor ikke bygge på MS-FSSHTTP/Cobalt. At implementere den ud fra den offentlige specifikation vil være en ikke-understøttet integration, der kan bryde uden varsel og ikke giver adgang til Microsofts nuværende tjeneste.

Kilder: [MS-FSSHTTP Join Coauthoring Session](https://learn.microsoft.com/en-us/openspecs/sharepoint_protocols/ms-fsshttp/87ca4a76-f156-4cc7-b2f2-f7624d5a9887), [MS-FSSHTTP Appendix B: Product Behavior](https://learn.microsoft.com/en-us/openspecs/sharepoint_protocols/ms-fsshttp/9ad3bd41-0f08-4f8b-ad2d-a894196a7e2e).

### 2.5 SharePoint Embedded

SharePoint Embedded lader en app opbevare filer i en Embedded-container og starte Word, Excel og PowerPoint på dem. Microsoft tilbyder her reel coauthoring, AutoSave, versionshistorik, deling og kommentarer gennem det samme Office-system, som Microsoft 365 bruger. Redigeringen foregår imidlertid **uden for appens UI**: Office for the web åbner i en ny fane eller et nyt vindue, Office desktop åbner i sit eget program, og Office for the web kan ikke indlejres i en iframe. Appen kan vise en skrivebeskyttet preview i en iframe, men ikke redigere dokumentet der.

For Quill betyder SharePoint Embedded, at Quill kan være filudbyder og sende brugeren videre til Word, men Quill bliver ikke deltager i Words coauthoring-session og kan ikke redigere i samme live-session. Det er en Office launch-integration, ikke en editor-integration. Office URI schemes (`ms-word:ofe|u|...` og `ms-word:ofv|u|...`) er kun kommandoer til at åbne en fil i Office; de bærer ingen redigerings- eller synkroniseringsprotokol.

Kilder: [Office co-authoring med SharePoint Embedded](https://learn.microsoft.com/en-us/sharepoint/dev/embedded/plan/office-collaboration-instead-of-building), [open Office files](https://learn.microsoft.com/en-us/sharepoint/dev/embedded/build/open-office-files), [Office URI schemes](https://learn.microsoft.com/en-us/office/client-developer/office-uri-schemes).

### 2.6 Office add-ins, Office.js og Word.Coauthoring

Office.js og `Word.Coauthoring` er API'er, som kører **inde i Word** som en add-in. `Word.Coauthoring` (WordApiDesktop 1.4) kan læse `authors`, `canCoauthor`, `canMerge`, `pendingUpdates`, `updates`, `conflicts` og `locks`. Det gør den ikke til en ekstern transportprotokol:

- API'et er bundet til add-in'ens `Word.RequestContext` inde i Word og kan ikke kaldes fra en ekstern desktop-editor.
- `Word.Coauthoring.locks` virker kun med legacy coauthoring-låse. Microsoft skriver, at det ikke gælder moderne OneDrive/SharePoint-coauthoring, hvor låsning håndteres automatisk af tjenesten, og at kald på et moderne dokument fejler med `GeneralException`.
- En add-in skal installeres eller udrulles til Word-brugeren (og event-aktivering kan kræve administration), hvilket direkte bryder kravet om, at Word-brugeren ikke skal installere plugins, add-ins eller ændre indstillinger.
- Selv med en add-in ville Quill stadig ikke være en deltager i Words coauthoring-session; add-in'en ville være kode, der kører inde i Words egen session.

Kilder: [Word.Coauthoring-klassen](https://learn.microsoft.com/en-us/javascript/api/word/word.coauthoring?view=word-js-preview), [tracked changes og Office.js](https://learn.microsoft.com/en-us/office/dev/add-ins/word/manage-tracked-changes).

### 2.7 Almindelig desktop Word kontra Word for the web

| Emne | Desktop Word | Word for the web |
|---|---|---|
| Hvordan åbnes filen? | Lokalt eller fra OneDrive/SharePoint via Words egne fil-API'er og Microsofts coauthoring-tjeneste. | I browseren gennem en WOPI-host eller Microsofts egen lagring. |
| Coauthoring | Word desktop kan coauthoring på filer i OneDrive/SharePoint med AutoSave og Microsofts tjeneste. | Real-time coauthoring mellem brugere i Office for the web; host'en får kun `PutFile` med hele filen periodisk (Word: hvert 30. sekund ved ændringer). |
| Ekstern editor som peer | Ingen offentlig API eller protokol. | Ingen offentlig API; WOPI beskriver host-operationer, ikke ekstern editor-deltagelse. |
| Live markør/presence | Findes mellem Office-deltagere i Microsofts session; ikke eksponeret til eksterne editorer. | Findes mellem Office for the web-deltagere; ikke eksponeret gennem WOPI. |
| Quill-integration | Kun filsync via Graph eller Microsoft-partnerskab/private protokol. | Quill kan være WOPI-host for Office for the web, men redigeringen foregår i Office, ikke i Quill. |

## 3. Konsekvens for accepttesten

| Kriterium i accepttesten | Kan det opfyldes med offentlige Microsoft-API'er? | Forklaring |
|---|---|---|
| Linux-bruger åbner et dokument i Quill | Ja | Quill åbner DOCX lokalt eller via Graph-download. |
| Windows-bruger åbner samme dokument i almindelig Word | Ja, hvis filen ligger i OneDrive/SharePoint | Word-brugeren åbner filen normalt med sin Microsoft 365-konto; ingen add-in eller indstilling ændres. |
| Begge skriver samtidig | Ja i filforstand, nej i samme session | Quill redigerer lokalt; Word redigerer og gemmer via AutoSave eller manuel gem. Det er to separate skriveprocesser mod samme fil. |
| Begge ser hinandens ændringer live | **Nej** | Quill kan ikke modtage Words live-deltaer. Quill kan opdage Words gemte version via Graph-polling/delta og flette den; Word modtager ikke Quills ændringer som coauthoring-deltaer. Om desktop Word automatisk indlæser en eksternt uploadet DOCX-version eller viser konflikt/genindlæsningsdialog, er ikke garanteret af dokumentationen og skal måles i fase 0. Live markør og "skriver nu"-status kan ikke vises. |
| Ingen ændringer går tabt | Delvist / kræver særlig sikring | Kun hvis fase 0 beviser, at en dokumenteret betinget commit afviser et samtidigt Word-save, så Quill kan hente og flette det. Graph giver ikke i sig selv en dokumenteret atomisk compare-and-swap hele vejen gennem Words direkte skrivning. Kan betinget commit ikke bevises, kan "ingen ændringer går tabt" ikke garanteres for automatisk upload med offentlige API'er. |
| Dokumentet kan gemmes og genåbnes i Word uden ødelagt formatering eller matematik | Ja, som mål med forbehold | Quill bevarer den indlæste `math.omml`-streng for urørte ligninger (Quills XML-serialisering, ikke nødvendigvis Words oprindelige bytes) og har roundtrip-tests for ligninger, kommentarer og ændringssporing. Word kan stadig ændre eller afvise sjældne OOXML-konstruktioner; derfor kræves pakkeniveau-bevarelse og en Word-test med komplekse dokumenter i fase 0 og i acceptance. |

**Dom:** Accepttesten som skrevet kan ikke bestås med nogen offentlig Microsoft-integration, fordi "samme live-session" og "ser hinandens ændringer live" ikke kan opfyldes for en ekstern editor. Hvis forretningen kan acceptere en **nært-samtidig filsync med synlig synkroniseringsstatus, konfliktblokering og versionsgenopretning** i stedet for live-session, er der en realistisk vej. Det kræver en eksplicit beslutning om ændrede acceptkriterier, før der implementeres.

En ændret accepttest for filsyncsvejen bør som minimum kræve:

1. Quill og almindelig desktop Word åbner samme DOCX fra OneDrive/SharePoint, uden add-in hos Word-brugeren.
2. Samtidige, ikke-overlappende ændringer fra begge sider bevares efter synkronisering, og dokumentet kan åbnes i Word uden reparationsdialog.
3. Overlappende ændringer fører til en tydelig konflikt, hvor begge versioner bevares og intet uploades stille.
4. OMML-ligninger, kommentarer og ændringssporing overlever turen Quill → Word og Word → Quill; uændrede ligninger bevarer deres gemte `math.omml`-streng (Quills XML-serialisering; Words oprindelige bytes er ikke garanteret uden rå kildesporing).
5. Quill viser tydelig status for sync, sidste Word-ændring og konflikt; Word-brugerens live markør og "skriver nu" indgår ikke i kravet.
6. En eller flere Graph-versioner og lokale snapshots kan bruges til at gendanne en tidligere tilstand.

## 4. Anbefalet arkitektur og Go/No-Go-gate

### 4.1 Valgmuligheder

| Mulighed | Hvad den giver | Vurdering |
|---|---|---|
| A. Strict live-session som peer i desktop Word | Ægte live coauthoring i samme session. | Kræver Microsoft-partnerskab, privat protokol eller ændret Word-workflow. Der findes ingen offentlig API. **Stop her, indtil Microsoft-kontakt/partnerskab er afklaret.** Byg ikke en motor på antagelser. |
| B. Graph-baseret filsync med tre-vejs-merge (anbefalet, hvis nært-samtidig accepteres) | Quill og Word redigerer hver sin kopi; Quill henter, fletter og uploader kun med en dokumenteret betinget commit; versionshistorik og konflikter; ingen add-in hos Word-brugeren. | Eneste realistiske vej med offentlige API'er. Genbruger Quills Rust-model og DOCX-lag. Løser ikke live-kravet og har en race- og Word-adfærdsrisiko, der skal afklares i fase 0. |
| C. Quill som WOPI-host/CSPP Plus-partner | Office for the web/desktop kan redigere hos Quill. | Uegnet: CSPP er for SaaS-lagringsudbydere, CSPP Plus er ekstremt selektivt og betalt, og redigeringen foregår fortsat i Office — ikke i Quill som peer. |
| D. Quill-til-Quill live coauthoring | Live samarbejde mellem Quill-instanser. | Kan overvejes separat senere, men løser ikke Word-kravet og må ikke bygges som en generisk motor, før Word-integrationen er afklaret, jf. opgavens begrænsning. |

### 4.2 Fase 0: Go/No-Go-test før automatisk upload

Go/No-Go-gaten gælder **automatisk upload**. Quill må gerne sammenligne versioner, flette lokalt, gemme snapshots og vise konflikter, men må ikke uploade til den åbne remote fil, før følgende er afprøvet og dokumenteret i en rigtig Microsoft 365-tenant med Windows og almindelig installeret Word. Testen kan udføres med et lille, isoleret værktøj eller manuelle Graph-kald. I koden er gaten håndhævet med `AUTO_UPLOAD_ALLOWED = false` i `crates/engine/src/microsoft.rs`, indtil testen er bestået og konstanten bevidst ændres i et senere ændringssæt.

1. **Word modtager Quill-upload:** Åbn en DOCX i Word desktop fra OneDrive/SharePoint med AutoSave som normalt. Upload en ændret DOCX via Graph fra et lille testværktøj, mens Word har filen åben. Observer om Word automatisk indlæser versionen, viser en dialog, overskriver den ved næste gem, eller nægter at åbne filen. Mål tiden.
2. **Word gemmer under Quills upload:** Test `deferCommit: true` med eksplicit commit med `If-Match`/`@microsoft.graph.sourceUrl` som primær kandidat, og almindelig upload-session med `If-Match` kun som sammenligning. Fremprovoker et Word-save mellem session-oprettelse og sidste fragment/commit. **Go-krav:** Word-versionen skal afvises med `412` (eller tilsvarende), så Quill kan hente og flette den; en overskrivning er No-Go for automatisk upload. Versionsgenopretning undersøges også, men er kun en nødløsning, ikke et acceptgrundlag for garantien.
3. **OOXML-roundtrip i Word:** Brug testdokumenter med OMML-ligninger, kommentarer, tracked changes, styles, billeder, tabel, header/footer, fodnoter og custom XML. Åbn i Word, gem, åbn i Quill, gem, åbn igen i Word. Kontroller for reparationsdialog, tabte ligninger, ændrede kommentarankre og mistede ukendte dele.
4. **Quill mod Word-gemte filer:** Åbn Word-gemte filer med Quills DOCX-læser/skriver, også kendte "svære" filer fra korpusset. Kontroller at Quill fejler synligt (`opaque_loss`) frem for at tabe dele, og at en pakkeniveau-baseline kan bevare urørte dele.
5. **Latens og detektion:** Mål Word-gemning → Quill detekterer via Graph-metadata/delta. Sammenlign polling med webhook via en lille offentlig relay, hvis det er tilgængeligt. Fastlæg en realistisk forventning; kald det ikke "live".

**Stop-regler:** Hvis Word desktop ikke kan indlæse Quill-uploadede versioner uden datatab eller gentagne reparationsdialoger, eller hvis en dokumenteret betinget commit ikke kan forhindre, at et samtidigt Word-save overskrives, skal filsyncsvejen ikke implementeres med automatisk upload. Så kræves enten Microsoft-partnerskab/privat protokol, en ændret arbejdsgang (fx at redigere i Quill eller Word for the web i en delt Office-session) eller en bevidst manuel eksport/konfliktkopi uden skrivning til den åbne remote fil.

## 5. Implementeringsplan for filsyncsvejen (automatisk upload kun ved Fase 0 Go)

Planen bygger **ikke** en generisk samarbejdsmotor. Den tilføjer en Microsoft 365-filsync til Quills eksisterende lag og genbruger dokumentmodellen, DOCX-laget og kommandoarkitekturen. Intet i planen ændrer Word-brugerens installation eller kræver en add-in. Lokal sammenligning, merge, snapshots og konfliktregistrering er implementeret i Fase 1; den lokale status- og konfliktstate samt Graph/OAuth-forbindelseslaget (device code, tokenlager og read-only metadata/download) er implementeret i Fase 2. Koblingen til engine/UI, Graph versions-/delta-kald og automatisk upload afventer stadig implementering og Fase 0-gaten.

### 5.1 Principper

- **Konservativ merge:** Kun ændringer, der tydeligt kan henføres til forskellige steder, flettes automatisk. Alt andet giver en synlig konflikt og blokerer upload.
- **Ingen stille overskrivning:** En upload må kun ske, hvis fase 0 har vist, at en dokumenteret betinget commit afviser et samtidigt Word-save. Den almindelige upload-session med `If-Match` kun ved oprettelse er ikke tilstrækkelig som garanti. Ved mismatch hentes og flettes igen; ved konflikt uploades intet. Hvis fase 0 ikke kan bevise en reel betinget commit, er automatisk upload No-Go.
- **Fail closed i DOCX:** Urørte OPC-pakkedele bevares byte for byte via et pakkeniveau-baseline; kendte uoversættelige eller ukendte dele i en redigeret del udløser en fejl/konflikt. Quills `opaque_loss`-adfærd bevares.
- **Modellen er sandhed for redigering:** Quill redigerer `wordcraft_doc::Document`, ikke XML-træer direkte. DOCX-serialiseringen sker via `wordcraft_docx`, så eksisterende OMML-, kommentar- og revisionslogik genbruges.
- **Al UI-handling er en kommando:** Nye funktioner registreres som `CommandSpec` i `crates/engine/src/microsoft.rs`, så CLI, kontrolkanal og MCP kan bruge dem uden særkode.
- **Ingen ny crate:** Laggrænserne i `xtask/src/layers.rs` overholdes uden ændringer. Hvis en senere opdeling kræver en ny crate, skal den registreres i `TABLE` med korrekt lag.

### 5.2 Filer og moduler (oprindelig plan)

Tabellen nedenfor er den oprindelige plan. Den nuværende implementering af forbindelseslaget ligger i `crates/cloud/src/graph/` med `mod.rs`, `auth.rs` (device code og refresh), `client.rs` (read-only metadata og download), `store.rs` (`microsoft365.json`), `util.rs`, `testserver.rs` og `tests.rs`. PKCE, `GraphWorker`, upload-session, versions/delta, abonnementer og de øvrige planlagte dele er ikke bygget endnu.

| Fil / modul | Lag | Ansvar og ændringer |
|---|---|---|
| `crates/cloud/src/graph/mod.rs` (ny) | L3 | `GraphClient`: tynde REST-kald mod Graph v1.0 med `ureq`: `me`, `drive_item` metadata med ETag, download af indhold og versioner, upload-session, eksplicit commit, versionsliste, delta, abonnementer. Størrelsesgrænser (samme ånd som Nextclouds 512 MiB), timeouts og max redirects. `Authorization: Bearer` sendes kun til Graph-API-kald på `graph.microsoft.com`; pre-autentificerede `uploadUrl`-requests får aldrig `Authorization`, og auth følges ikke med til andre hosts ved redirect. Ingen hemmeligheder i logs. |
| `crates/cloud/src/graph/auth.rs` (ny) | L3 | OAuth 2.0 authorization code med PKCE (S256) mod Microsoft identity platform. Åbner systembrowseren via `open`-craten (desktop-only afhængighed, allerede brugt i `apps/wordcraft`) og lytter på loopback til redirect; device-code-flow som fallback til hovedløse miljøer, hvis tenanten tillader det. Refresh-token og access-token fornyes før udløb; `401` giver én refresh og genforsøg, ellers `AuthRequired`. Ingen client secret i desktopklienten. |
| `crates/cloud/src/graph/secret.rs` (ny) | L3 | `GraphSecret` og `GraphSecretStore` i brugerens settings-mappe (fil `microsoft365.json`, `0600` på Unix) efter samme mønster som `crates/cloud/src/secret.rs`. Indeholder account/tenant, token og udløbstid; refresh-token holdes i `Zeroizing<String>`. Nextcloud-filen røres ikke. |
| `crates/cloud/src/graph/types.rs` (ny) | L3 | Minimale serde-typer: `DriveItem`, `DriveItemVersion`, `UploadSession`, `Subscription`, Graph-fejlkonvolut, `Retry-After`. Ukendte JSON-felter ignoreres; ingen SDK-afhængighed. |
| `crates/cloud/src/graph/worker.rs` (ny) | L3 | `GraphWorker` med `GraphJobKind` og svarkanal, så UI og editor aldrig venter på netværk. Nextclouds eksisterende `Worker` i `crates/cloud/src/worker.rs` ændres ikke. Jobtyper dækker sign-in/refresh, metadata, download, upload, versions, konfliktcheck og `wait`-polling. |
| `crates/cloud/src/lib.rs`, `crates/cloud/Cargo.toml` | L3 | Eksporterer `pub mod graph`; udvider `Error` med Graph-relevante varianter (`Conflict`, `Auth`, `Throttled`, `NotFound`) uden at ændre Nextcloud-adfærd. Tilføjer workspace-afhængigheder `sha2` og `getrandom` til PKCE, state og indholdshash samt desktop-only `open = "5"` til systembrowseren. Udvider `crates/cloud/src/url.rs` til Graph-URL'er; ingen ny `url`-afhængighed. Ingen `reqwest`, MSAL, OpenID- eller Graph-SDK. |
| `crates/doc/src/identity.rs` (ny) | L1 | Stabile id'er: `ParaId`/`TextId` (OOXML `w14:paraId`/`w14:textId`) på afsnit og objektnøgler til lister/tabeller. Id'er genereres unikt for nye afsnit, bevares fra DOCX, og duplikater afvises. Ingen brug af hukommelsesadresser eller tilfældige tal uden kollisionskontrol. |
| `crates/doc/src/sync.rs` (ny) | L1 | Ren modeldiff og tre-vejs-merge: `diff(base, side)` og `merge(base, local, remote) -> Merged` eller `Conflicts`. Bloknøgler bygger på stabile afsnits-id'er; tekstændringer i samme afsnit sammenlignes på tegnområder og formateringsruns. Disjunkte ændringer flettes; overlap, samtidig formatering af samme område og strukturkonflikter returnerer eksplicitte `Conflict`-poster med begge sider. |
| `crates/doc/src/lib.rs`, `crates/doc/src/para.rs` | L1 | Tilføjer id-felter med serde-defaults til afsnit/objekter, eksporterer `identity` og `sync`, og sikrer at eksisterende konstruktører, `PartialEq` og serialisering opdateres konsekvent. Eksisterende `Comment`, `Revision`, `Math` og `InlineObject` genbruges. |
| `crates/docx/src/sync.rs` (ny) | L2 | Pakkeniveau-baseline og del-merge: læser DOCX som en `PackageSnapshot` med alle OPC-dele og hashes. Fletter base/ours/theirs: uændrede dele bevares byte for byte; dele ændret af kun én side tages fra den side; dele ændret af begge eller ukendte dele kræver modelunderstøttelse eller giver konflikt — de droppes aldrig. `word/document.xml` skrives fra den merged `Document`; øvrige modificerede dele (fx `comments.xml`) håndteres via model eller konflikt. |
| `crates/docx/src/read/mod.rs`, `write/mod.rs`, `write/story.rs` | L2 | Læser `w14:paraId`/`w14:textId` for alle afsnit (ikke kun sidste afsnit i kommentarer) ind i modellen; skriver dem tilbage og genererer friske id'er til nye afsnit. Udvider writer'en med en valgfri `PackageBaseline`, så urørte dele, relationer, content types, media, custom XML og indlejrede objekter bevares. `opaque_loss` forbliver en hård fejl. |
| `crates/docx/src/write/math.rs` | L2 | Ingen ændring af princip: uændret `math.omml` skrives ordret; redigerede ligninger har `omml` ryddet i `crates/doc/src/edit.rs`/`cmd/equation.rs` og skrives fra `math.nodes`. Tilføjer/låser tests, så en urørt lignings gemte `math.omml`-streng er uændret gennem Quill-læs/skriv, og en redigeret ligning er gyldig OMML. Strengen kommer fra `e.to_xml()` i `read/math.rs`; Words oprindelige bytes er ikke garanteret uden separat rå kildesporing. |
| `crates/engine/src/microsoft.rs` (ny) | L4 | `SyncState`/`SyncSession`, state machine, baseline-snapshots med generation/hash, single-flight (én sync-operation pr. dokument), sammenkædning af ventende kald, dokument-`document_id`/`rev`-guard mod sene svar, pollingtidsplan og kommandoer med `specs()`. Koordinerer `wordcraft_cloud::graph`, `wordcraft_docx::sync` og `wordcraft_doc`-merge. Ejer også konfliktlisten, versionslisten og seneste remote metadata. Nextclouds `crates/engine/src/cloud.rs` forbliver separat. |
| `crates/engine/src/lib.rs`, `crates/engine/src/cmd/mod.rs`, `crates/engine/src/session.rs` | L4 | Tilføjer `pub mod microsoft`, registrerer `v.extend(crate::microsoft::specs())`, og tilføjer `pub microsoft: SyncState` på `Session`. `Session::edit_snapshot` og destructureringen skal opdateres eksplicit; sync-state er host-wiring og skal ikke rulles tilbage med Undo. En anvendt remote-merge er **ikke** en almindelig undo-post: den rydder undo/redo-historikken for at fjerne snapshots fra før merge, så Undo ikke kan rulle Word-ændringer tilbage. Baseline opdateres atomært med merged dokument plus generation/hash; nye lokale ændringer efter merge er undo-bare. `set_document`/åbn nulstiller sync-baseline. |
| `crates/engine/src/io.rs` | L4 | Genbruges uændret til `open_bytes_with`/`save_bytes_with`. Al pakkeniveau-logik ligger i `wordcraft_docx`; ingen Microsoft-logik i den generiske I/O-dispatcher. |
| `crates/engine/src/cmd/file.rs` | L4 | Provider-aware routing af manuel Gem/Save As: `file.save` på et M365-dokument starter M365-sync i stedet for at kræve lokal `s.path` eller åbne lokal Save As; `file.saveAs` med lokal sti gemmer en lokal kopi uden at overskrive remote (ny remote fil sker via `m365.saveAs`); lokal- og Nextcloud-gemning er uændret. Testes for både kommando, CLI og UI. |
| `crates/ui-egui/src/panes.rs`, `crates/ui-egui/src/lib.rs` | L6 | Ny fane **Microsoft 365** i Navigation ved siden af Nextcloud: log ind/ud, vælg fil i OneDrive/SharePoint, åbn, vis sync-status, versionsliste/restore og konfliktpanel med valg (behold lokal, brug Word-version, gem begge som kopi). Statuslinjen viser sync-status og sidste Word-ændring. AutoSave-tick omkring `lib.rs:1791` og `answer_save_changes`/`save_for_prompt`/`autosave_block` skal kende M365-bindingen: M365-dokumenter må ikke havne i lokal Save As eller blokeres fordi `path` mangler; `file.save` synker, og `dirty` ryddes først efter bekræftet commit. Ved lukning/New/Open skal "Don't Save" annullere ventende upload og frigive bindingen uden at uploade. Nextcloud-flowet skal være uændret. |
| `docs/microsoft-365-sync.md` (ny) og link fra `docs/cloud.md` | Dokumentation | Brugervejledning, login, scopes, status, konflikter, versionsgenopretning og kendte grænser. `docs/gaps.md` #22 og `docs/target-app-parity.md` opdateres, når funktionen findes. Link til denne rapport. |
| `crates/cloud-server` | — | **Bruges ikke** til filsyncen. Den eksisterende demo er en plaintext-OT-server og må ikke fremstilles som Word-integration. En senere webhook-relay kan være en lille, separat funktion med offentlig HTTPS og signaturvalidering; den er ikke nødvendig for polling-baseline. |

### 5.3 Dataflyt og tilstande

```text
Word desktop  ⇄  OneDrive/SharePoint  ⇄  Microsoft Graph
                                             ⇅ metadata/ETag, download, upload-session,
                                               versioner, delta/notifikationer
Quill desktop:
  ui-egui (M365-fane, status, konflikt)
      ⇅ kommandoer
  engine::microsoft (SyncState, baseline, merge-orkestrering)
      ⇅                      ⇅
  cloud::graph           docx::sync + doc::sync
  (auth/HTTP/worker)     (pakke-baseline, DOCX, model-merge)
```

**Brugerens fem synkroniseringsstatusser (vist direkte i Quill):**

| Status i Quill | Dansk label | Intern betydning |
|---|---|---|
| `Synced` | **Synkroniseret** | Quill og Word/OneDrive/SharePoint har samme version. |
| `Pending` | **Ændringer afventer** | Quill har lokale ændringer, eller et lokalt merge-resultat afventer upload. Automatisk upload er låst, indtil Fase 0 er Go. |
| `RemoteNewer` | **Word har gemt en nyere version** | Word/OneDrive/SharePoint har en nyere version, som Quill ikke har overskrevet eller anvendt endnu. Brugeren kan indlæse Word-versionen. |
| `Conflict` | **Konflikt kræver handling** | Begge sider har ændret samme enhed, eller merge-reglerne kan ikke afgøre det sikkert. Intet er overskrevet eller uploadet; brugeren vælger lokal eller Word-version. |
| `Failed` | **Synkronisering mislykkedes** | Sammenligning, læsning, merge eller netværk fejlede; årsagen vises i detaljen. |

Interne hændelser (forbindelse, download, versionssammenligning, merge, konflikt, løsning) gemmes i synkroniseringshistorikken og vises ikke som en sjette status. Statuslinjen viser den aktuelle af de fem statusser, når en Microsoft 365-synkronisering er aktiv. Den præcise danske tekst findes i `SyncStatus::label_da`; den engelske UI-tekst i `SyncStatus::label`.

**Login og åbning:**

1. Brugeren vælger **Microsoft 365** i Quill. Transporten i `crates/cloud/src/graph/` bruger OAuth 2.0 device code: `OAuthClient::start_device_code` giver `user_code`, `verification_uri` og en visningsklar besked, `poll_device_code` følger intervallet (også `slow_down`) og skelner mellem afvist og udløbet kode, og `refresh` fornyer tokens. Tokens gemmes i `microsoft365.json` (`0600`, atomisk) via `MicrosoftTokenStore`. Standard-scope er `Files.Read offline_access`, indtil Fase 0 er Go. Selve UI-kommandoen `m365.connect` og åbning af systembrowseren er **ikke** bygget endnu.
2. `m365.list`/`m365.open` henter metadata og indhold via Graph. Ved åbning gemmes `base_bytes` (original DOCX), `base_etag`, `base_version`, `driveId`, `itemId`, `webUrl` og en normaliseret modelhash i applikationens sync-cache — ikke i dokumentmappen.
3. Dokumentet åbnes med `open_bytes_with` som normalt. `Session.microsoft` kender tilknytningen. AutoSave og manuel Gem routes til M365-sync i stedet for lokal fil eller Nextcloud. `file.save` i `crates/engine/src/cmd/file.rs` og UI'ens `answer_save_changes`/`save_for_prompt`/lukkehåndtering skal kende bindingen: Ctrl+S synker til M365 uden lokal `s.path`; Save As med lokal sti gemmer en kopi uden at overskrive remote; "Don't Save" ved lukning/New/Open annullerer ventende upload og frigiver bindingen uden at uploade. `file.close` selv udløser kun UI'ens lukkeprompt.

**Redigering og synkronisering:**

1. Quill redigerer lokalt i `Document`. AutoSave-timeren (eksisterende 2,5 s-debounce i `ui-egui`) og et periodisk check (start fx 2 s aktiv/op til 15 s idle, justeres efter fase 0) kalder `m365.syncNow`/`m365.check`.
2. `check` henter metadata; ved samme ETag som baseline er der intet at gøre. Ved ny ETag (eller delta-hint) downloades remote DOCX til et nyt snapshot.
3. Remote DOCX læses med `wordcraft_docx::read`. `doc::sync::merge(base_doc, local_doc, remote_doc)` beregner enten et merged dokument eller en konfliktliste.
4. Ved merge anvendes resultatet på sessionen som én atomisk kommando, der **rydder undo/redo-historikken** (så Undo ikke kan rulle Word-ændringer tilbage) og opdaterer baseline generation/hash; markering og view genopbygges. Er `document_id` eller sessionens `rev` ændret siden downloadstart, kastes svaret og merge gentages mod det nyeste lokale dokument.
5. Quill serialiserer den merged `Document` til DOCX med pakke-baseline. Automatisk upload er kun tilladt, hvis fase 0 har bevist, at en dokumenteret betinget commit — `deferCommit: true` med eksplicit commit med `If-Match` og `@microsoft.graph.sourceUrl`, eller en anden officielt dokumenteret mekanisme — afviser et samtidigt Word-save. Upload-sessionen oprettes lige før upload; `uploadUrl` er pre-autentificeret og må ikke have `Authorization`-headeren, og auth må ikke følge med ved redirect. Chunks er 5–10 MiB og et multiplum af 320 KiB; filer under 60 MiB kan sendes som ét range i sessionen. Ved `412` startes en ny download/merge-cyklus; intet tvinges igennem. Hvis fase 0 ikke kan bevise betinget commit, findes der ingen sikker automatisk upload: så er fase 0 No-Go, eller produktet må kun tilbyde manuel eksport/konfliktkopi uden at skrive til den åbne remote fil.
6. Efter commit verificeres returneret ETag og metadata, og der kontrolleres straks for en nyere version. Baseline opdateres først, når den nye version er bekræftet. En samtidig Word-version må ikke være blevet overskrevet; hvis den er det, er det en fejl i gate-kravet, og versionsgenopretning er kun en nødløsning. Kan en samtidig version ikke flettes, oprettes konflikt og Word-versionen bevares.

**Single-flight og generationsværn:** Der må højst være én sync-/upload-operation pr. dokument. AutoSave, polling, `m365.check`, manuel Gem og versionskald sammenkædes i `SyncState`; en upload må ikke starte for en nyere generation end den merged version. Hver asynkron merge bærer `document_id`, sessionens `rev` og baseline-generation, og anvendes kun hvis alle stadig matcher; ellers kastes svaret og cyklussen startes igen.

**Konflikt:** Ved `Conflict` uploades intet. UI viser hvilke afsnit/ligninger/kommentarer der er i konflikt, og brugeren kan vælge lokal version, remote/Word-version eller "gem begge" som en ny DOCX-kopi (`navn (konflikt ÅÅÅÅ-MM-DD HHMM).docx`) i samme mappe eller lokalt. Begge snapshots gemmes i cachen, og den remote version forbliver urørt, indtil brugeren vælger.

**Versioner og gendannelse:** `m365.versions` viser Graph-versioner (metadata) plus lokale snapshots med tid, forfatter og hash. Gendannelse henter den valgte versions indhold, viser en forskel/merge mod aktuel fil og uploader som en **ny** version med samme betingede uploadvej; historikken slettes ikke. Hvis Graph-versionen ikke kan hentes eller er udløbet efter administrationspolitik, bruges lokale snapshots.

**Kommandoer implementeret nu:** `microsoft.status`, `microsoft.history`, `microsoft.resolve` (`{"choice":"local"|"remote"}`), `microsoft.applyRemote` og `microsoft.disconnect`. `microsoft.status` returnerer både den engelske label og `labelDa` med de fem danske statusser samt `autoUploadAllowed: false`. `Session::microsoft_connect`, `Session::microsoft_sync_remote`, `Session::microsoft_resolve` og `Session::microsoft_apply_remote` er indgangene for den kommende Graph-worker; de sammenligner, fletter lokalt og registrerer konflikter, men uploader aldrig.

**Planlagte Graph-kommandoer (ikke implementeret endnu):** `m365.connect`, `m365.list`, `m365.open`, `m365.syncNow`, `m365.check`, `m365.saveAs`, `m365.versions`, `m365.restore`, `m365.wait`. Indtil Graph/OAuth-transporten og Microsoft 365-fanen findes, kan forbindelsen kun sættes op gennem engine-API'et; automatisk upload er under alle omstændigheder låst af Fase 0-gaten. Der må ikke vises en falsk "Word skriver nu"- eller live markørstatus.

### 5.4 Merge-regler for DOCX, OMML, kommentarer og ændringssporing

Merge sker på Quills model og er bevidst konservativ. Tabellen er udgangspunktet; hver regel skal have en tilsvarende test i `crates/doc/src/sync.rs` og/eller `crates/docx/tests/sync.rs`.

| Indhold | Nøgle / enhed | Automatisk merge | Konflikt når |
|---|---|---|---|
| Brødtekstafsnit, overskrifter, lister | `w14:paraId` + blokstruktur | Nye afsnit fra hver side indsættes på deres relative plads; ændringer i forskellige afsnit flettes; tekstændringer i samme afsnit flettes hvis tegnområderne er disjunkte og formateringen ikke overlapper. | Begge ændrer samme tegnområde; den ene sletter et afsnit den anden redigerer; begge ændrer liste-/nummereringsegenskaber eller afsnitsstruktur. |
| Runs og tegnformatering | Afsnittets tegnområder og `CharProps` | Formatering fra én side over et område, som den anden side ikke redigerer eller formaterer, bevares. | Begge ændrer formatering på overlappende område, eller formatering og tekst ændres samtidig på samme område. |
| Tabeller | Række-/celle- og afsnits-id'er | Celleindhold flettes via afsnits-id'er, når tabelstrukturen er uændret. | Begge ændrer række-/kolonnestruktur; strukturændring på én side kombineret med celleændring på den anden; fletning af celler på begge sider. |
| OMML-ligninger | `InlineObject::Equation` som atomisk objekt | Uændret ligning beholder den indlæste `math.omml`-streng og skriver den uændret; dette er Quills serialiserede XML fra `read_omath`, ikke en garanti for Words oprindelige bytes. Kun én side redigerer → redigeringen anvendes og OMML genereres fra `math.nodes`. | Begge redigerer samme ligningsobjekt (medmindre den gemte `math.omml`-streng er identisk), eller ligningen flyttes/slettes på den ene side og redigeres på den anden. OMML splittes aldrig. |
| Kommentarer | `Document::comments` id + `CommentStart`/`CommentEnd`-ankre | Nye kommentarer fra begge sider med forskellige id'er flettes; tekst/resolve/reply fra kun én side anvendes. Ved id-kollision tildeles nye id'er og alle ankere opdateres atomisk. | Samme kommentar ændres på begge sider, eller begge flytter/sletter samme anker. |
| Ændringssporing | `Revision`-metadata på runs/afsnit samt `w:ins`/`w:del`/move-navne | Word-revisioner bevares som de er; Quill-revisioner tilføjes med eksisterende author/date/move_name. Ingen accept/reject sker automatisk. | Begge redigerer samme reviderede område, eller begge ændrer samme revision/accept-status; move-parringer brydes. |
| Felter, bokmærker, hyperlinks, objekter, ukendt markup | Atomiske objekter + anker-id | Kun én side ændrer objektet → den side vinder; urørt markup bevares. | Begge ændrer samme objekt/anker, eller et objekt kan ikke genskabes af modellen. `opaque_loss` er fortsat en fejl. |
| Headers, footers, fodnoter, slutnoter | Separate stories med afsnits-id'er | Første fase: konservativ. Kun én side ændrer en story → den anvendes. | Begge ændrer samme story. Udvidelse til afsnitsmerge i disse stories kan komme senere med egne tests. |
| Styles, nummerering, tema, settings | Pakkedel + model | Kun én side ændrer dokumentets styles/numbering/theme/settings → den anvendes. | Begge ændrer samme del. Nye styles med forskellige id'er kan senere flettes, men ikke i første version. |
| Media, indlejrede objekter, custom XML, VBA | Pakkedel/objektreference og hash | Byte-identiske dele bevares; kun én side ændrer en del → den anvendes; urørte dele kopieres ordret fra baseline. | Begge ændrer samme del/objekt. `.docm` og VBA er først i senere fase; makroer bevares altid eller giver konflikt. |

### 5.5 Afhængigheder og Microsoft 365-opsætning

**Rust-afhængigheder:**

- Genbrug fra workspace: `serde`, `serde_json`, `ureq` (rustls/gzip, kun desktop), `base64`, `percent-encoding`, `zeroize`, `thiserror`, `log`, `quick-xml`/`zip` i DOCX-laget, `sha2`, `getrandom`.
- Nye workspace-brugte afhængigheder i `crates/cloud`: `sha2` (PKCE S256 og indholdshash) og `getrandom` (code verifier/state), samt desktop-only `open = "5"` til at åbne systembrowseren (bruges allerede i `apps/wordcraft`). `crates/cloud/src/url.rs` udvides til Graph-URL'er; ingen ny `url`-afhængighed.
- Ingen nye tunge afhængigheder: intet Microsoft Graph SDK, ingen MSAL/OpenID Connect-crate, ingen `reqwest`. Det passer til Quills eksisterende minimale HTTP- og tokenmønster og undgår endnu et TLS-stack.
- Browser-buildet (`wasm32`) får samme "ikke tilgængelig her"-adfærd som Nextcloud; Graph-klienten kompileres kun på desktop. `Cargo.lock` opdateres, når afhængighederne tilføjes.

**Microsoft Entra ID og Graph:**

- Der skal oprettes en app-registrering i Entra ID (public client, ingen client secret i appen). Desktop-brugeren logger ind med sin Microsoft 365-konto; appen får delegated tilladelse, ikke application permission.
- Udgangspunkt for scopes: `Files.ReadWrite`, `User.Read` og `offline_access` til brugerens egen OneDrive. Adgang til vilkårlige SharePoint-biblioteker eller delte drev kan kræve `Sites.ReadWrite.All` og/eller `Files.ReadWrite.All` og dermed administrator-consent; det afklares i fase 0 ud fra den konkrete tenant og mindste-privilegium-princippet.
- Loopback-redirect til `http://127.0.0.1:<port>` foretrækkes; device code bruges kun som fallback. Tenantens Conditional Access, MFA, device compliance, admin-consent og ekstern deling kan blokere eller kræve ekstra trin; det skal testes i den rigtige tenant.
- Tokens gemmes kun i den private settings-fil (`0600`), aldrig i almindelige præferencer, logger eller dokumentet. Refresh-token zeroizes ved drop. Brugeren kan logge ud og slette filen.
- `Authorization: Bearer` sendes kun til Graph-API-kald på `graph.microsoft.com`. Upload-sessionens pre-autentificerede `uploadUrl` må aldrig modtage bearer-tokenet, og redirects må ikke videresende auth til en anden host; det kræver egne tests i mock-serveren.
- Graph-fejlhåndtering: `401` → én refresh; `403`/consent → `AuthRequired`; `429` → respektér `Retry-After` og eksponentiel backoff; `5xx` → begrænset antal genforsøg; `412` → ny merge-cyklus; `404`/`410` → filen mangler eller er slettet, vis tydelig fejl og bevar lokale ændringer. Skriveoperationer gentages aldrig ukritisk.

### 5.6 Testscenarier

| ID | Scenario | Forventet resultat | Hvor / type |
|---|---|---|---|
| T0 | Den oprindelige accepttest: Linux-Quill og Windows-desktop Word redigerer samtidig og ser hinandens ændringer live i samme session. | **Kan ikke bestås med offentlige API'er.** Dokumenteres som blokeret af Microsofts API-flade; bruges ikke som release-kriterium, før kriteriet er ændret eller der er en Microsoft-aftale. | Manuel, dokumentation |
| T1 | Fase 0: Word desktop har en DOCX åben i OneDrive/SharePoint; Quill-upload via Graph sker mens Word er åben. | Fase 0-rapport viser præcis Word-adfærd (auto-indlæsning/dialog/overskrivning), latens og eventuelle reparationsdialoger. Stop-regel vurderes. | Manuel, rigtig tenant + Windows/Word |
| T2 | Word gemmer samtidig med Quills upload; test `deferCommit`/eksplicit commit som primær kandidat og session-`If-Match` som sammenligning. | Go kun hvis Quills skrivning afvises med `412` (eller tilsvarende), så Word-versionen kan hentes og flettes. Kan en samtidig Word-version overskrives, er det No-Go for automatisk upload; versionsgenopretning er kun nødløsning. | Manuel fase 0 + mock Graph-test |
| T3 | Samtidig redigering i forskellige afsnit (Quill ændrer afsnit 1, Word ændrer afsnit 2). | Begge ændringer findes i merged DOCX; ingen dubletter; status går tilbage til Synkroniseret. | `doc::sync`-unit + `engine`-integration |
| T4 | Samtidig redigering i samme afsnit på disjunkte tegnområder. | Begge indsættelser bevares; runs og formatering er konsistente. | `doc::sync`-unit + property-test |
| T5 | Overlappende redigering i samme tekstområde, samme formatering eller samme tabelstruktur. | `Conflict` returneres; intet uploades; begge versioner vises og kan gemmes som kopi; remote er urørt. | `doc::sync` + `engine`-integration |
| T6 | OMML: uændret ligning efter Word- og Quill-save; redigeret ligning fra Quill; samtidig redigering af samme ligning. | Den gemte `math.omml`-streng er uændret gennem Quill-læs/skriv (ikke en garanti for Words oprindelige bytes); redigeret ligning giver gyldig OMML og kan åbnes i Word; samtidig redigering giver konflikt. | `docx`-roundtrip + `doc::sync`; Word-smoke |
| T7 | Kommentarer og tracked changes fra Word og Quill, herunder svar/resolve og move-revisioner. | Kommentarankre og revisioner bevares; id-kollisioner remappes; ingen accepter/afvis sker automatisk; samtidig ændring af samme kommentar giver konflikt. | `docx`-roundtrip + `doc::sync`; Word-smoke |
| T8 | Kompleks DOCX med billeder, header/footer, fodnoter, custom XML, indlejret objekt og ukendt markup. | Urørte pakkedele er byte-identiske efter merge; kendt uoversættelig markup giver `opaque_loss`; ukendte dele droppes aldrig. Quill åbner og gemmer uden stille tab. | `docx/tests/sync.rs` + korpus |
| T9 | Mock Graph: upload-session med 5–10 MiB-chunks, chunk-grænser, `412`, `429 Retry-After`, `5xx`, afbrudt upload, genoptagelse og redirect til anden host. | Chunks er under 60 MiB og multipla af 320 KiB; `412` starter ny merge; `429` backoff; ingen ukritisk gentagelse af writes; ingen token i logs; intet `Authorization`-header på `uploadUrl` eller efter redirect. | `crates/cloud/src/graph/testserver.rs` bag `testkit` |
| T10 | Versionshistorik og gendannelse: vælg en ældre Graph-version og en lokal snapshot; gendan som ny version. | Aktuel fil overskrives ikke uden betinget upload; historikken bevares; brugeren ser hvad der gendannes. | Engine-integration + mock Graph |
| T11 | Offline, udløbet token, manglende samtykke, slettet fil og manglende rettigheder. | Lokale ændringer bevares; status viser `Offline`/`AuthRequired`/`Error`; ingen datatab; ingen uendelige genforsøg. | Engine/cloud-tests |
| T12 | Quill ændrer og gemmer, Word åbner og gemmer, Quill åbner og gemmer igen med rigtig Word desktop. | Word åbner uden reparationsdialog; ligninger er redigerbare; kommentarer og tracked changes vises korrekt; formatting er bevaret. | Manuel acceptance på Windows med Word desktop |
| T13 | Regression for Nextcloud. | Eksisterende `cloud.*`-kommandoer, worker og etag-konflikt opfører sig uændret; M365-state påvirker ikke Nextcloud-dokumenter. | Eksisterende cloud/engine/ui-tests |
| T14 | Overlappende sync-kald og lokal redigering under download; Undo efter merge; Ctrl+S, Save As og luk med "Don't Save" på et M365-dokument. | Kun én sync/upload pr. dokument; sene svar kastes; Undo kan ikke rulle Word-ændringer tilbage; Ctrl+S synker, Save As gemmer lokal kopi uden at overskrive remote, "Don't Save" uploader intet og frigiver bindingen. | `engine`-tests + UI-kittest |

Testlag: unit-tests i `crates/doc/src/sync.rs`, `crates/docx/src/sync.rs`, `crates/cloud/src/graph/tests.rs` og `crates/engine/src/microsoft.rs`, integrationstests i `crates/docx/tests/sync.rs` og `crates/doc/tests/sync.rs`, samt mock Graph-server i `crates/cloud/src/graph/testserver.rs` bag `testkit`-featuren. Tests i `crates/engine/tests/microsoft_sync.rs` samt UI-pane- og statuslinje-kittest findes ikke endnu. Rigtige Word-tests kan ikke køre på Linux og skal være en dokumenteret Windows-testmatrix med mindst Current Channel og én LTSC-version; testfilen må ikke committes, hvis den er genereret af Word.

### 5.7 De besluttede faser 0–3 og aktuel status

| Fase | Indhold og acceptkrav | Afhænger af | Status 23. december 2026 |
|---|---|---|---|
| **Fase 0 – Bevis upload-garantien** | Test i rigtig Microsoft 365-tenant med almindelig desktop Word på Windows efter afsnit 4.2: Quill skal kunne opdage og afvise en upload, når Word har gemt en nyere version. Dokumentér 412/afvisning, Word-adfærd ved ekstern upload, OOXML/OMML-roundtrip og latens i en skriftlig gate-rapport. **Ved No-Go må automatisk upload ikke aktiveres.** | Testtenant, Entra-appregistrering, Windows-maskine med desktop Word | **Ikke kørt.** Blokeret af manglende adgang til tenant/Word. Gaten er håndhævet i koden med `AUTO_UPLOAD_ALLOWED = false`. |
| **Fase 1 – DOCX- og OOXML-merge** | Tre-vejs-merge med versionssammenligning (`Equal`, `LocalAhead`, `RemoteAhead`, `Diverged`), snapshots, konfliktregistrering og bevarelse af OMML, kommentarer og ændringssporing. | Kan bygges uden tenant; automatisk upload afhænger af Fase 0 | **Kerne implementeret og testet:** `crates/doc/src/sync.rs`, `crates/docx/src/sync.rs`, stabile `sync_id`/`w14:paraId` i `doc`/`docx`, snapshots og konflikter; tests i `crates/doc/tests/sync.rs` og `crates/docx/tests/sync.rs`. Konservativt udgangspunkt: ikke-overlappende almindelig tekst i samme afsnit flettes; samtidige ændringer i samme tabel, samme afsnit med inline-objekter/OMML, forskellig formatering eller ikke-kompatible revisionslister giver konflikt. Øvrige stories/part-niveau og urørte OPC-dele byte-for-byte er ikke udvidet til fuld pakke-baseline endnu. |
| **Fase 2 – Quill-integration** | OneDrive/SharePoint-forbindelse, dokumentstatus, synkroniseringshistorik og tydelig konfliktløsning. De fem statusser skal vises direkte i Quill; automatisk upload må ikke aktiveres før Fase 0 Go. | Fase 0 for auto-upload; Graph-transport og UI kan bygges med mock-tests | **Delvist implementeret:** fem-statusmodellen, status i statuslinjen, snapshot-historik, konfliktregistrering og løsningskommandoer (`local`/`remote`), `applyRemote` og statuskommandoer i `crates/engine/src/microsoft.rs`. Forbindelseslaget i `crates/cloud/src/graph/` har OAuth 2.0 device code (`OAuthClient`, `DeviceCodePoll`), privat tokenlager `microsoft365.json` (`0600` på Unix, atomisk, zeroize) og en read-only Graph-klient (`GraphClient`) til metadata efter item-id eller sti samt download via Graph-content (følger `302` til en forudautoriseret URL uden at sende bearer-tokenet) med metadata- og størrelseskontrol før og efter download; standard-scope er `Files.Read offline_access`, og der findes ingen upload-metode. 17 mock-tests kører mod `MockGraph` bag `testkit`. **Mangler:** kobling af Graph-klient og tokenlager til `MicrosoftSync`/worker og kommandoer, Microsoft 365-fane/dialog med historik og synlig konfliktløsning i UI, provider-aware Gem/Save As/luk-routing samt Graph versions-/delta-kald. Automatisk upload er ikke implementeret og er låst. |
| **Fase 3 – Praktiske brugertests** | Rigtige arbejdsgange med én person i Word og én i Quill: samtidige redigeringer, Gem som/Save As, offline arbejde og matematiske formler (OMML skal overleve import, merge og eksport). Testmatrixen i afsnit 5.6 bruges som grundlag. | Fase 0–2 og adgang til Word/Windows/tenant | **Ikke kørt.** Kræver Fase 0-adgang og den færdige Graph/UI-forbindelse. |

Automatisk upload må kun aktiveres efter et dokumenteret **Go** i Fase 0 og praktiske brugertests i Fase 3. Er Fase 0 **No-Go**, kan Quill stadig tilbyde manuel eksport/konfliktkopi og lokalt merge/visning, men ikke automatisk skrivning til den åbne remote fil. Fase 1–2 må ikke kaldes "live coauthoring"; produktteksten skal bruge "synkroniseret med Word/OneDrive" eller tilsvarende.

### 5.8 Risici og hvad der ikke kan garanteres

| Risiko | Konsekvens | Modvirkning |
|---|---|---|
| Word desktop reagerer ikke som håbet på en eksternt uploadet version | Quill kan ikke levere ændringer, mens Word har filen åben; brugeren skal lukke/genåbne eller bruge en anden arbejdsgang. | Fase 0-test; stop-regel; eventuel Microsoft-kontakt eller ændret workflow. |
| Samtidigt Word-save og Quill-upload rammer samme tidsvindue | Mulig overskrivning af en Word-version; "ingen ændringer går tabt" kan ikke garanteres af offentlige API'er alene. | `deferCommit`/eksplicit betinget commit verificeret i fase 0; efterkontrol. Hvis betinget commit ikke afviser samtidigt Word-save, er automatisk upload No-Go; versionsgenopretning er kun nødløsning. |
| Word afviser eller reparerer Quill-genereret DOCX | Formatering, ligninger eller dele kan blive ødelagt i Word. | Pakkeniveau-baseline, `opaque_loss`, korpustests, manuel Word-test før release. |
| Graph-notifikationer er for langsomme eller kræver offentlig server | Quill ser ændringer sent eller kan ikke bruge notifikationer. | Polling som primær mekanisme; webhook kun som valgfri acceleration; tydelig status og latensforventning. |
| Tenantpolitikker blokerer login eller scopes | Brugeren kan ikke forbinde OneDrive/SharePoint. | Loopback login, device-code-fallback, mindste-privilegium-scopes, fase 0 i den rigtige tenant; tydelig fejl og vejledning. |
| Merge er for optimistisk | Ændringer kan blive flettet forkert eller gå tabt i modellen. | Konservativ regel: kun entydige, disjunkte ændringer flettes; alt andet er konflikt; property-tests og "gem begge". |
| Omfanget glider mod en generisk samarbejdsmotor | Stor kompleksitet uden at Word-integrationen er afklaret. | Planen indeholder kun M365-filsync; Quill-til-Quill live coauthoring er en separat beslutning og implementeres ikke her. |
| Store dokumenter og store billeder | Langsom upload, hukommelsesforbrug og timeouts. | Worker uden for UI-tråden, chunking 5–10 MiB, størrelsesgrænser, resumable session, ingen fuld fil i UI-tråden. |
| Id-kollisioner på kommentarer, revisioner og afsnit | Ankere peger på forkert indhold. | Unikke id'er, atomar remapping, validering ved læsning/skrivning, konflikt hvis et anker ikke kan placeres sikkert. |

**Kan ikke garanteres med offentlige Microsoft-API'er:**

- At Quill deltager i samme live-session som desktop Word, eller at begge parter ser live tastetryk, markører og presence.
- At desktop Word automatisk indlæser en eksternt uploadet version uden dialog eller genåbning; det skal måles i fase 0.
- At samtidige skrivninger aldrig kan tabes i enhver tidsmæssig kombination, medmindre fase 0 viser, at en dokumenteret betinget commit giver en reel atomisk garanti hele vejen.
- At vilkårlige Word-dokumenter bevarer 100 % formatering efter en Quill-edit; målet er fail-closed bevarelse og testdækning, ikke en teoretisk garanti for alle OOXML-konstruktioner.
- En fast øvre latensgrænse for hvornår Word viser Quills ændring, eller hvornår Quill ser Words ændring; Graph-polling og webhook har begge forsinkelse.
- At Graph-versioner findes i en bestemt periode; det styres af tenantens administrering, og Quills lokale snapshots er derfor et supplement.
- At kommentarer, tracked changes eller presence kan læses/skrives som separate live-API'er; Graph flytter kun filen, og Office.js kræver kode inde i Word.

## 6. Næste skridt

Beslutningerne er låst: Go/No-Go-gaten fastholdes, arbejdet følger Fase 0–3 i afsnit 5.7, OMML/kommentarer/ændringssporing skal bevares, og Quill viser de fem statusser **Synkroniseret**, **Ændringer afventer**, **Word har gemt en nyere version**, **Konflikt kræver handling** og **Synkronisering mislykkedes**.

1. **Etablér Fase 0-miljøet:** Microsoft 365-testtenant, Entra-appregistrering og Windows-maskine med almindelig desktop Word. Gennemfør testen i afsnit 4.2 og skriv gate-rapporten. Indtil den foreligger, forbliver `AUTO_UPLOAD_ALLOWED = false`.
2. **Færdiggør Fase 2 uden auto-upload:** Device code, tokenfilen `microsoft365.json` (`0600`) og Graph metadata/download er bygget med mock-tests bag `testkit`. Næste skridt er at koble `cloud::graph` til `MicrosoftSync`/en baggrunds-worker og kommandoer, tilføje Graph versions-/delta-kald samt Microsoft 365-fanen med tydelig historik-/konfliktvisning oven på den eksisterende state. Først når Fase 0 er dokumenteret Go, må betinget upload og provider-aware Gem/Save As/luk-routing bygges og aktiveres.
3. **Kør Fase 3:** Test samtidig redigering i Word og Quill, Save As/Gem som, offline arbejde og matematiske formler efter testmatrixen i afsnit 5.6. Kontrollér især at OMML overlever import, merge og eksport, og at en konflikt aldrig overskriver en nyere Word-version.
4. **Rækkefølge og sprog:** Fase 0 og 3 kræver rigtig tenant/Windows og kan ikke verificeres i Linux-miljøet. Fase 1-kernen, den lokale Fase 2-state og Graph-forbindelseslaget er verificeret med målrettede mock-tests; de må ikke omtales som "live coauthoring", og automatisk upload må ikke aktiveres på baggrund af mock-tests alene.

## 7. Kilder

Alle kilder er Microsofts offentlige dokumentation og besøgt 23. december 2026:

- WOPI og CSPP: [WOPI REST API Reference](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/rest/), [Integrate with Microsoft 365 for the web](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/online/overview), [Co-authoring using Microsoft 365 for the web](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/online/scenarios/coauth), [Set up a host page](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/online/hostpage).
- CSPP Plus: [CSPP Plus Program Overview](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/plus/overview), [WOPI extensions for coauthoring overview](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/plus/coauthoring/coauthoring-protocol-about), [Supporting services (OCS og RTC)](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/plus/services), [Host quality requirements](https://learn.microsoft.com/en-us/microsoft-365/cloud-storage-partner-program/plus/host-quality-reqs).
- Microsoft Graph: [OneDrive resource](https://learn.microsoft.com/en-us/graph/api/resources/onedrive), [driveItem: createUploadSession](https://learn.microsoft.com/en-us/graph/api/driveitem-createuploadsession?view=graph-rest-1.0), [driveItem: update](https://learn.microsoft.com/en-us/graph/api/driveitem-update?view=graph-rest-1.0), [driveItem: delta](https://learn.microsoft.com/en-us/graph/api/driveitem-delta?view=graph-rest-1.0), [List versions](https://learn.microsoft.com/en-us/graph/api/driveitem-list-versions?view=graph-rest-1.0), [Change notifications overview](https://learn.microsoft.com/en-us/graph/change-notifications-overview).
- MS-FSSHTTP/Cobalt: [Join Coauthoring Session](https://learn.microsoft.com/en-us/openspecs/sharepoint_protocols/ms-fsshttp/87ca4a76-f156-4cc7-b2f2-f7624d5a9887), [Appendix B: Product Behavior](https://learn.microsoft.com/en-us/openspecs/sharepoint_protocols/ms-fsshttp/9ad3bd41-0f08-4f8b-ad2d-a894196a7e2e).
- SharePoint Embedded og Office launch: [Add Office co-authoring without building it](https://learn.microsoft.com/en-us/sharepoint/dev/embedded/plan/office-collaboration-instead-of-building), [Open Office files from your app](https://learn.microsoft.com/en-us/sharepoint/dev/embedded/build/open-office-files), [Office URI schemes](https://learn.microsoft.com/en-us/office/client-developer/office-uri-schemes).
- Office add-ins: [Word.Coauthoring class](https://learn.microsoft.com/en-us/javascript/api/word/word.coauthoring?view=word-js-preview), [Manage tracked changes in Word](https://learn.microsoft.com/en-us/office/dev/add-ins/word/manage-tracked-changes).
