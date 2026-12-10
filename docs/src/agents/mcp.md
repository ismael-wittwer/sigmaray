# MCP server

`sigmaray mcp` speaks the [Model Context Protocol](https://modelcontextprotocol.io) over stdio.
Relative paths are resolved against the server's working directory, so start it in your project
(or pass absolute paths).

## Cursor

`.cursor/mcp.json` in the project, or `~/.cursor/mcp.json` for every project:

```json
{
  "mcpServers": {
    "sigmaray": {
      "command": "sigmaray",
      "args": ["mcp"],
      "env": { "SIGMARAY_AUTO_DOWNLOAD": "1" }
    }
  }
}
```

## Claude Code

```sh
claude mcp add sigmaray -- sigmaray mcp
claude mcp add sigmaray --scope project -- sigmaray mcp      # shared in .mcp.json
```

## Claude Desktop

`claude_desktop_config.json` (Settings, Developer, Edit Config):

```json
{
  "mcpServers": {
    "sigmaray": {
      "command": "C:\\Tools\\sigmaray\\sigmaray.exe",
      "args": ["mcp"]
    }
  }
}
```

Claude Desktop doesn't start servers in a project folder, so use absolute paths in requests, or
wrap the command to `cd` first.

## VS Code and other clients

Any client that launches stdio servers works the same way: command `sigmaray`, argument `mcp`.
With Docker:

```json
{
  "command": "docker",
  "args": ["run", "--rm", "-i", "-v", "${workspaceFolder}:/work", "ghcr.io/ismael-wittwer/sigmaray", "mcp"]
}
```

## Tools

| Tool | Does |
|---|---|
| `list_ops`, `describe_op` | Discover ops, ports, params schemas and examples |
| `recipe_schema` | The recipe JSON Schema with an example |
| `run_recipe` | Run a recipe given inline (object, TOML or JSON text) or by `path`; `inputs` replaces recipe inputs |
| `job_status`, `cancel_job` | Follow or stop jobs started with `async: true` (`wait: true` blocks until done) |
| `list_models` | Local models with licences and install state, and cloud providers |
| one tool per op, e.g. `normal_from_height`, `seamless_make`, `bake_mesh` | Run that op with typed inputs and params |

Op tools and `run_recipe` accept `output_dir`, `overwrite` (`error`, `replace`, `skip`),
`preview_size`, `return_images` (attach PNG thumbnails) and `async`. Results are returned both as
text and as `structuredContent`; failures set `isError` with the same error object as the CLI.
Send a `progressToken` to receive `notifications/progress` while long jobs (bakes, AI ops) run,
and `notifications/cancelled` stops a running call.

The server's `instructions` tell the model the conventions above, so a plain prompt such as
"make a tileable Unreal material from `scans/bark.jpg`" works without further setup.
