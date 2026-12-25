# Storage checks: IFC in S3, Azure Blob or on a VPS

Checks the use cases of [Cloud storage](https://ifcnext.org/docs/cloud-storage.html)
on this machine, with no cloud account: `storage-mock.mjs` stands in for the
three stores.

| Port | Stands in for | Checks |
|---|---|---|
| 9100 | a VPS / nginx serving files | GET, HEAD, Range, ETag, CORS; `/private/...` needs `?sig=demo-presign` |
| 9101 | the same server without CORS headers | what a bucket without a CORS rule does to a browser |
| 9200 | Amazon S3 (path-style) | verifies Signature V4, in headers and in presigned URLs (expiry included) |
| 9300 | Azure Blob Storage (Azurite addressing) | verifies Shared Key; accepts the SAS token `sv=2022-11-02&sp=rl&sig=TESTSIG` |

The keys are test values that only the mock knows (`TESTKEYID` /
`test-secret-not-real`, account `devacct`).

## Automatic checks (CLI and HTTP API)

```powershell
cargo build --release -p ifcnext-cli
node examples/storage-check/run-checks.mjs
```

20 checks: the CLI on `http://`, `s3://`, `az://` and presigned URLs, `.ifc.gz`,
wrong or missing credentials, conversion to GLB, `ifcnext serve` over a bucket
(listing, queries, CORS, `..`), and the requests a browser makes with a
presigned URL. Exit code 1 if one fails.

## The 3D viewer by hand

```powershell
node examples/storage-check/storage-mock.mjs C:\path\to\store requests.jsonl
```

`C:\path\to\store\bim\...` holds the objects (bucket and container `bim`).
Serve the repository (`node examples/web-viewer/serve.mjs 8000`) and open:

- VPS: `http://localhost:8000/examples/web-viewer/?file=http%3A%2F%2F127.0.0.1%3A9100%2Fbim%2Fprojects%2Fa%2Fapartment.ifc`
- S3 presigned: make a URL with `node examples/storage-check/presign.mjs projects/a/apartment.ifc 3600`,
  then pass it URL-encoded as `?file=`
- Azure SAS: `http://127.0.0.1:9300/devacct/bim/projects/a/apartment.ifc?sv=2022-11-02&sp=rl&sig=TESTSIG`, URL-encoded

`requests.jsonl` records every request and whether its signature was valid.
