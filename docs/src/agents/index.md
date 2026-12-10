# Agent integration

Sigmaray is built to be driven by coding agents and automation as much as by people. There are
three ways in, all backed by the same engine and the same op registry:

| Interface | Start it | Best for |
|---|---|---|
| CLI with `--json` | `sigmaray <op> ... --json` | Agents with a shell; scripts and CI |
| MCP server | `sigmaray mcp` | Cursor, Claude, and any MCP client ([setup](mcp.md)) |
| HTTP API | `sigmaray serve` | Services, other languages, remote machines ([reference](http.md)) |

## Discover, then act

An agent never has to guess flags or param names:

1. `sigmaray manifest` (MCP: `list_ops`, HTTP: `GET /v1/manifest`) returns every op with ports,
   params JSON Schema, defaults and a CLI example, the recipe schema, map kinds, exit codes,
   event types, models, providers and export presets.
2. `sigmaray ops describe <op> --json` (MCP: `describe_op`) gives one op in full.
3. Run an op directly, or describe the whole job as a [recipe](../recipes.md) and run that.

Every op is also its own MCP tool (`normal_from_height`, `pbr_from_color`, ...) with a typed input
schema, so MCP clients can call generators without writing recipes.

## Behaviour agents can rely on

- **Strict params.** Unknown params, wrong types and out-of-range values fail with exit code 2 and
  a message that lists the valid params. Nothing is silently ignored.
- **No overwrites by default.** Existing outputs fail with exit code 4 (`output_exists`); pass
  `--overwrite` (MCP/HTTP: `"overwrite": "replace"`) or `--skip-existing` (`"skip"`).
- **Structured errors.** With `--json`, errors are `{"ok": false, "error": {"code", "message",
  "exit_code"}}` on stdout, and the process exits with that code ([table](../cli.md#exit-codes)).
- **Results describe themselves.** Every written file reports its path, size, kind, colour space,
  bit depth and SHA-256. Scalar and JSON outputs (seam score, bake report, cloud usage) are in
  `values`.
- **Cheap retries.** Nodes are cached by content hash, so re-running with one param changed only
  recomputes what depends on it. Over MCP and HTTP, `preview_size` runs a fast low-resolution pass
  without writing files; on the CLI, `--dry-run` validates without running.
- **Progress.** `--events ndjson` on the CLI, `notifications/progress` over MCP (send a
  `progressToken`) and Server-Sent Events over HTTP.
- **No surprise costs or downloads.** Cloud ops run only when a provider is named and a key is set,
  and report an estimated cost. Models download only when installed explicitly or with
  `SIGMARAY_AUTO_DOWNLOAD=1`.
- **Visual checks.** MCP and HTTP accept `return_images: true` to attach PNG thumbnails of the
  outputs, so a multimodal agent can look at what it made. `seamless.check` and the bake report
  give numbers to check instead.

## A typical agent loop

```sh
sigmaray pbr scan.jpg -o maps/ --json                     # make everything
sigmaray tiling-check maps/scan_albedo.png --json         # values["op.score"].value: 3.1, a visible seam
sigmaray seamless scan.jpg --method patchmatch -o tiled/ --json
sigmaray tiling-check tiled/scan_image.png --json         # 1.2: seamless
sigmaray pbr tiled/scan_image.png --name scan -o maps/ --overwrite --json
```

For baking, check `values["op.report"].value.ray_miss` and `warnings`, and re-run with larger
`--front-distance`/`--back-distance` (or a cage) when misses are high.
