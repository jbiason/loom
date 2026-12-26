@CONTRIBUTING.md

## For Claude

- **Ask before adding a dependency,** including a feature that brings one in:
  say which one and why, and wait for the answer.
- **Until the first release, change the existing migrations** that create the
  tables, instead of adding new ones for schema changes. Nobody has data to
  migrate yet. Remind the user to delete their database when that happens.
