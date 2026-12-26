# Security policy

## Supported versions

ifcnext is in its 0.x series. Security fixes go into the latest 0.x release only; please upgrade
to it before reporting.

| Version | Supported |
|---|---|
| latest 0.x release (and `main`) | yes |
| older releases | no |

## Reporting a vulnerability

Please do not open a public issue, pull request or discussion for a vulnerability.

Report it privately through GitHub's private vulnerability reporting: open the
[Security tab](https://github.com/chuongmep/ifc-next/security) of the repository and choose
**Report a vulnerability**. Include:

- the ifcnext version (`ifcnext --version`) and how you run it (CLI, SDK and language, `serve`,
  `mcp`, Docker, WebAssembly),
- the steps or a minimal file that reproduces the problem,
- if it helps, the output of `ifcnext doctor --json` (or the `diagnostics` operation); it holds
  no model contents or secrets,
- what an attacker gains (crash, memory corruption, file access, code execution, ...).

We aim to acknowledge a report within a week. We will agree on a fix and a disclosure date with
you, and credit you in the advisory and the [changelog](CHANGELOG.md) unless you prefer otherwise.

## Scope

In scope: everything in this repository, in particular

- parsing untrusted IFC files (the core library, the C ABI and every SDK, the WebAssembly module);
- `ifcnext serve` (HTTP API and MCP over HTTP): authentication, path confinement to `--root`,
  uploads and writes, CORS and the local-server checks, resource limits;
- `ifcnext mcp` (MCP over stdio) and the tools it offers to AI agents;
- remote model locations (`https://`, `s3://`, `az://`) and the handling of their credentials;
- the Docker image and `compose.yaml`, and `deploy/`.

Out of scope: problems that need an attacker who already has the server token, write access to
the served folder or control of the machine; denial of service against a server exposed without
the reverse proxy limits described in the
[self-hosting guide](https://ifcnext.org/docs/self-hosting.html#https-with-a-reverse-proxy); and vulnerabilities
in third-party dependencies that do not affect ifcnext (report those upstream).
