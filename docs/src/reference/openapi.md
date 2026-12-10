# OpenAPI

The HTTP API is described by an OpenAPI 3.1 document, generated from the same registry as the
server. Each op has its own `POST /v1/ops/{id}/run` operation with a typed `params` schema, so
code generators produce one typed function per op.

- From a running server: `GET /openapi.json`
- From the CLI: `sigmaray openapi > openapi.json`
- For the built-in ops: [`openapi.json`](openapi.json) (regenerated on every release)

Installed plugins appear in the server's and the CLI's document, not in the file above.

```sh
npx @openapitools/openapi-generator-cli generate -i http://127.0.0.1:7878/openapi.json -g python -o sigmaray-client
```

See [HTTP API](../agents/http.md) for authentication, jobs and events.
