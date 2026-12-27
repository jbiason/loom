@CONTRIBUTING.md

## For Claude

- **Ask before adding a dependency,** including a feature that brings one in:
  say which one and why, and wait for the answer.
- **Never change a migration that was in a release** (since 1.0.0). A schema
  change gets a new one, which keeps the data: people have journals to keep, and
  their databases already ran the old ones.
- **Keep `/v1` of the API compatible,** since people write their own spinners.
  Adding fields to the answers is fine, and so are optional ones in the
  requests.
