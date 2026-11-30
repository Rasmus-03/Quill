# Changelog

## 1.2.0 — Danish school writing that survives a real .docx

A release about the places your writing lives: a Nextcloud server, an Obsidian vault, and the page in front of you.

- **Danish proofing**: spelling from an installed Hunspell Danish dictionary (Stavekontrolden and friends; nothing is bundled), our own conservative grammar rules (doubled words, a missing capital after a full stop, `og og`), and Danish hyphenation from the hyph-utf8 patterns. A Danish document is proofed in Danish without being told, and an English one is not
- **The shape tool is pinned by a test**: a shape inserted from the ribbon can be grabbed, dragged and resized on the page — the old field report (#142) is closed, and a test keeps it that way
- **Danish school templates of our own**: File › New offers an *Opgaveark* (the subject, the name, the class and the date, the task, room for the answer and for notes), a *Rapportforside* (the title, the author, the subject, the class, the date and the supervisor) and a two-column *Håndout* for a lesson. The text and the layout are ours
- **The maths tab finds Maxima on a Mac**. An app started from Finder runs with `/usr/bin:/bin:/usr/sbin:/sbin` and nothing else, so `brew install maxima` was invisible and the tab claimed Maxima was missing. The engine now searches the Homebrew and MacPorts prefixes after `PATH`, the status line and the error name the platform's own install command (`brew install maxima` on macOS), and macOS no longer runs the `ulimit -v` wrapper — it has no `RLIMIT_AS`, so the wrapper only printed a warning into every call
- **The maths tab says what happened, in Danish**. A solve that found nothing now says which of the four cases it was: no solution ("Ligningen har ingen løsning"), every number is a solution ("Løsningen er alle tal — skriv et uligheds- eller intervalkrav"), only complex roots ("Kun komplekse løsninger — søg i C") or Maxima could not solve it symbolically ("Kan ikke løses symbolsk — prøv numerisk løsning"). A division by zero and a pole in the solution are told apart too. The tab's labels, groups, dialogs and messages are Danish throughout, and the command ids (`math.beregn`, `math.enhed`, `math.isoler`) are unchanged

## Unreleased
