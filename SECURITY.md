# Security Policy

## Supported Versions

Security fixes target the current `main` branch and the latest published Docker
image, `battermanz/hatchdoor:latest`.

## Deployment Notes

Hatchdoor serves a private Markdown vault. Treat every network-exposed instance
as sensitive:

- Finish the setup before other people can reach the instance. Whoever opens the
  setup link first becomes the admin; the link is in a file in the state folder
  that only the server's own user can read.
- The web app and the HTTP API need a sign-in, also from the server's own
  computer. The health checks, the startup progress, the manual and the sign-in
  routes themselves are open.
- Hatchdoor can be reached from the internet with HTTPS in front of it. It
  refuses plain HTTP from outside the home network. Name the proxy or tunnel in
  `HATCHDOOR_TRUSTED_PROXY`: without that, its visitors look like the home
  network. [How to put Hatchdoor on the
  internet](docs/user-vault/02%20Guides/How%20to%20put%20Hatchdoor%20on%20the%20internet.md)
  has the recipes.
- Keep the state folder private. It holds the keys of the sign-in codes,
  readable, and fingerprints of passwords, agent
  keys and sign-ins, never the values themselves, but it can hold Git tokens.
- Enable MCP only for trusted clients. Give each agent an agent key of its own,
  at the lowest level and on the fewest Vaults that will do, and cancel a key
  that got out.
- Keep the SQLite cache outside the Markdown vault. The cache is disposable, but
  the vault is the source of truth.
- For a Git-backed Vault, use an HTTPS token scoped to that one repository.
  Watch for sync failures in the Vault's Git console under Settings, or in the
  `git` and `git_error` fields of each Vault from MCP `list_vaults` or
  `GET /api/v1/vaults`. Hatchdoor sends the token only to the scheme, host and
  port of the Vault's repository URL, once per attempt; a redirect to another
  host gets no token, and a rejected token is not retried until someone acts.

## Network reach of Git Vaults

Anyone who can create or edit Vaults, through the Web UI or the HTTP API, can
make the server open an HTTPS connection to any host they name as a repository
URL. That includes private and LAN addresses (`127.0.0.1`, `10.0.0.0/8`, `192.168.0.0/16`, the container
network) and hosts that redirect elsewhere. Hatchdoor deliberately keeps no
address allow-list or block-list, because self-hosted Git servers on the LAN
are a normal setup. Only give Vault-management access to people you would let
reach those addresses from the server, or restrict the container's outbound
network if that is a concern.

## Reporting Vulnerabilities

Open a private security advisory or contact the maintainer before publishing
details. Include affected version, deployment mode, reproduction steps, and
whether the issue can expose or mutate vault content.
