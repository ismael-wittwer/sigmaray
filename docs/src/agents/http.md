# HTTP API

```sh
sigmaray serve                                   # http://127.0.0.1:7878
sigmaray serve --addr 0.0.0.0:7878 --allow-remote --token "$SIGMARAY_TOKEN"
```

The server binds to localhost by default. Binding elsewhere needs `--allow-remote` and a token;
clients then send `Authorization: Bearer <token>` (every route except `/v1/health`). Paths in
requests are files on the server's machine, relative to its working directory. The full schema is
served at `/openapi.json` and listed in the [OpenAPI reference](../reference/openapi.md).

| Route | |
|---|---|
| `GET /v1/health` | Version, op count, GPU |
| `GET /v1/manifest` | Everything an agent needs to discover the API ([agents](index.md)) |
| `GET /v1/ops`, `GET /v1/ops/{id}` | Op list, one op with params schema |
| `POST /v1/ops/{id}/run` | Run one op |
| `POST /v1/recipes/run` | Run a recipe |
| `POST /v1/recipes/validate` | Check a recipe and return its execution plan |
| `GET /v1/jobs`, `GET /v1/jobs/{id}` | Job list, job status and result |
| `DELETE /v1/jobs/{id}` | Cancel a job |
| `GET /v1/jobs/{id}/events` | Server-Sent Events for a job |
| `GET /v1/jobs/{id}/preview/{output}?size=512` | PNG preview of an image output, e.g. `normal.normal` |
| `GET /v1/models`, `GET /v1/providers` | Local models, cloud providers |

## Running an op

```sh
curl -s localhost:7878/v1/ops/normal.from_height/run -H 'content-type: application/json' -d '{
  "inputs": { "height": "rock_height.png" },
  "params": { "strength": 2, "format": "directx" },
  "output_dir": "maps",
  "overwrite": "replace"
}'
```

```json
{
  "ok": true,
  "job": "sync",
  "duration_ms": 57,
  "outputs": [{ "from": "op.normal", "path": "maps/rock_height_normal.png", "kind": "normal",
                "color_space": "non_color", "width": 2048, "height": 2048, "bit_depth": "16",
                "sha256": "bad7…", "skipped": false }],
  "values": { "op.normal": { "type": "image", "min": 0.01, "max": 1.0, "mean": 0.63 } }
}
```

Request fields, for ops and recipes alike:

| Field | |
|---|---|
| `inputs` | Port name (op) or recipe input name to file path |
| `params` | Op params; omitted ones use defaults |
| `output_dir` | Where outputs go |
| `overwrite` | `error` (default), `replace` or `skip` |
| `preview_size` | Run at this size, return thumbnails, write nothing |
| `return_images` | Add base64 PNG thumbnails of image outputs as `images` |
| `async` | Return `{ "job": id }` at once and run in the background |
| `dry_run` | Validate and plan only |

`POST /v1/recipes/run` takes `recipe` (an object, or TOML or JSON text) or `path`, plus `base_dir`
for resolving the recipe's relative paths.

## Long jobs

```sh
job=$(curl -s localhost:7878/v1/recipes/run -H 'content-type: application/json' \
  -d '{"path": "bark.sigma.toml", "async": true}' | jq -r .job)
curl -N localhost:7878/v1/jobs/$job/events
```

```text
event: job_started
data: {"event":"job_started","job":"19a90690b540","nodes":3}

event: node_progress
data: {"event":"node_progress","node":"height","fraction":0.1,"message":"analysing luminance"}

event: output_written
data: {"event":"output_written","from":"detailed.normal","path":"out/bark_normal.png"}

event: job_finished
data: {"event":"job_finished","job":"19a90690b540","ok":true,"duration_ms":1127}
```

Events are `job_started`, `node_started`, `node_progress`, `node_finished` (with `cached`),
`node_failed`, `output_written`, `job_finished` and `log`; a client that connects late first
receives the events it missed. `GET /v1/jobs/{id}` returns `status` (`running`, `succeeded`,
`failed`, `cancelled`), `progress`, and the same `result` or `error` a synchronous call returns.

## Errors

Errors use the CLI's error object, `{"ok": false, "error": {"code", "message", "exit_code"}}`,
with these statuses:

| Status | When |
|---|---|
| 400 | Bad params, recipe or input |
| 401 | Missing or wrong token |
| 404 | Unknown op, job or output |
| 409 | Output exists, or job cancelled |
| 502 | Cloud provider error |
| 503 | Model or plugin not installed |
| 500 | Op failure |
