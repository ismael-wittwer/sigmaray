# Command line

`sigmaray` runs every generator as a subcommand, plus commands for recipes, batches, models,
plugins and the agent servers. `sigmaray <command> --help` lists every flag with its default and
range; `sigmaray ops list` lists the generators.

## Generators

Each op is a subcommand under its id (`normal.from_height`) and its short alias (`normal`). The
first positional argument is the main input; other inputs are flags named after their ports.

```sh
sigmaray height rock.jpg -o maps/                         # maps/rock_height.png
sigmaray normal maps/rock_height.png --strength 2 --format directx
sigmaray ao maps/rock_height.png --radius 0.05
sigmaray pbr rock.jpg --normal-format directx --pack unreal_orm -o maps/   # every map, plus ORM
sigmaray seamless rock.jpg --method patchmatch -o tiled/
sigmaray height rock.jpg --ai-model depth-anything-v2-small --ai-weight 0.6
sigmaray bake --low low.fbx --high high.obj --maps normal,ao,curvature --res 4096 -o baked/
```

Output files are named by `--template` (default `{name}_{port}.{ext}`), where `{name}` is the
input's file stem (or `--name`), `{port}` the output port and `{ext}` from `--ext`. `--outputs`
picks which ports to write, `--bit-depth` sets 8, 16 or 32 bits. Existing files are an error
(exit code 4) unless you pass `--overwrite` or `--skip-existing`.

Params can also come from `--params '{"strength": 2}'`, `--params @params.json` or
`--set strength=2`. Unknown params are rejected with the list of valid ones.

## Recipes

A recipe is a node graph in TOML or JSON (see [Recipes and node graphs](recipes.md)):

```sh
sigmaray run material.sigma.toml -o out/
sigmaray run material.sigma.toml --input color=other.jpg --set normal.strength=3
sigmaray run material.sigma.toml --dry-run --json          # validate and print the plan
```

## Batches

`batch` runs one recipe once per file. Each file replaces one recipe input and becomes `{name}`,
so a recipe written for one texture exports a full set for each:

```sh
sigmaray batch material.sigma.toml textures/ -o out/
sigmaray batch material.sigma.toml "scans/*.jpg" hero.png -o out/ --overwrite --json
sigmaray batch bake.sigma.toml meshes/ --input low -r          # meshes, recursively
```

| Flag | Meaning |
|---|---|
| `--input NAME` | Which recipe input each file replaces (default: the recipe's only input) |
| `-o, --output-dir` | Where outputs go (default: next to each file) |
| `-r, --recursive` | Also search sub-folders |
| `--fail-fast` | Stop at the first failure (default: keep going and report) |
| `--set NODE.PARAM=VALUE` | Override a param for every file |

Folders expand to the files with the same kind of extension as the input they replace (images or
meshes); `*` and `?` wildcards work in the last path component on every platform. With `--json` the
result lists every file with `ok`, its outputs or its error. If any file fails, the exit code is
the first failure's.

## Discovery and output for scripts

```sh
sigmaray ops list --json
sigmaray ops describe normal --json      # ports, params schema, defaults, examples
sigmaray schema recipe                   # JSON Schema of the recipe format
sigmaray manifest                        # all of the above in one document
sigmaray info --json                     # version, GPU, execution provider, installed models
```

With `--json` the result goes to stdout as one JSON document and logs go to stderr.
`--events ndjson` streams progress events (`job_started`, `node_started`, `node_progress`,
`node_finished`, `output_written`, `job_finished`) to stderr while the command runs.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | Generic error |
| 2 | Usage error: bad arguments or params |
| 3 | Input missing or invalid |
| 4 | Output exists (use `--overwrite`) |
| 5 | Op failed |
| 6 | Cancelled |
| 7 | Plugin or model missing |
| 8 | Network or provider error |

## Other commands

| Command | Does |
|---|---|
| `sigmaray models list`, `info`, `install`, `import`, `verify`, `remove`, `dir` | Local AI models ([guide](guides/models.md)) |
| `sigmaray keys set`, `list`, `remove` | API keys for cloud providers ([guide](guides/byok.md)) |
| `sigmaray plugin new`, `test`, `install`, `approve`, `list` | Plugins ([guide](extending.md)) |
| `sigmaray mcp` | MCP server on stdio ([guide](agents/mcp.md)) |
| `sigmaray serve` | HTTP API ([guide](agents/http.md)) |
| `sigmaray openapi` | OpenAPI 3.1 document of the HTTP API |
| `sigmaray docs ops`, `docs models` | Regenerate the reference pages |
| `sigmaray tiling-check image.png` | Seam score, 3×3 preview and seam heatmap |
| `sigmaray sky image --to cube` | Seamless sky from a panorama, cube map, mirror ball or photo ([guide](guides/sky.md)) |

`--device gpu|cpu` (or `SIGMARAY_DEVICE`) forces the compute device; the default uses the GPU when
there is one.
