# Licensing — decided 2026-11-29

**License: GPL-3.0-only**, plus additional terms under GPL-3.0 section 7. No registered trademark.

## Why

- Goal: software stays free; nobody sells a closed copy.
- GPL-3.0 forces anyone who distributes a modified copy to release its full source under GPL-3.0, free for everyone. A paid closed clone becomes illegal; a paid open clone has little to sell.
- OSI-approved, so winget, Scoop, Hacker News, Reddit and sponsors accept it.
- Fact: no open-source license can stop a fork from taking donations.

## Name protection without a trademark registration

GPL-3.0 section 7 lets us add these terms, no registration needed:

- **7(e)** — the project name and logo are not licensed. Forks must use a different name and logo.
- **7(c)** — modified versions must be clearly marked as changed and must not claim to be the original.

Put them in `NOTICE` at the repo root and reference it from the README:

```
Additional terms under GPL-3.0 section 7:
(c) Modified versions must be marked as changed from the original and must not
    be presented as the original project.
(e) This license grants no rights to use the project name, logo, or icon.
    Distributed modified versions must use a different name, logo, and icon.
```

Using the name publicly from day one also builds an unregistered (common-law) claim in many countries. That claim is weaker than a registration.

## Contributions

Use DCO (`Signed-off-by:` line in each commit). It is lighter than a CLA. Trade-off: changing the license later needs agreement from every contributor.

## Rejected

| Option | Why not |
| --- | --- |
| MIT | Anyone can sell a closed rebrand |
| AGPL-3.0 | Network clause adds nothing for a desktop app |
| PolyForm Noncommercial | Not open source; hurts trending, packaging and contributors |
