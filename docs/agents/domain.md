# Domain Docs

How engineering skills should consume this repository's domain documentation.

## Before exploring, read these

- `GLOSSARY.md` at the repository root, if it exists.
- `GLOSSARY-MAP.md` at the repository root if it exists; read each relevant context glossary it points to.
- `docs/adr/`; in a multi-context repository, also check context-scoped ADR directories.

If these files do not exist, proceed without suggesting they be created upfront. Domain-modeling creates them lazily when terms or decisions are resolved.

## Layout

This repository is configured for the single-context layout:

```text
/
├── GLOSSARY.md
├── docs/adr/
└── src/
```

## Use the glossary's vocabulary

Use glossary terms when issue titles, refactor proposals, hypotheses, or tests name domain concepts. Do not drift to avoided synonyms.

## Flag ADR conflicts

If proposed work contradicts an existing ADR, surface the conflict explicitly rather than silently overriding it.
