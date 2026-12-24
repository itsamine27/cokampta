# Issue tracker: GitHub

Issues and specs for this repo live as GitHub issues. Use the `gh` CLI for all operations.

## Conventions

- Infer the repository from `git remote -v`; `gh` does this automatically inside the clone.
- Create an issue: `gh issue create --title "..." --body "..."`
- Read an issue: `gh issue view <number> --json number,title,body,labels,comments`
- List issues: `gh issue list --state open --json number,title,body,labels,comments`
- Comment: `gh issue comment <number> --body "..."`
- Apply/remove labels: `gh issue edit <number> --add-label "..."` / `--remove-label "..."`
- Close: explain in a comment, then run `gh issue close <number>`.

File issues only in `itsamine27/cokampta`.

## Pull requests as a triage surface

**PRs as a request surface: no.**
