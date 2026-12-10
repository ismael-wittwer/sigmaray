# Recipes and node graphs

A recipe is a small node graph: named inputs, op nodes and the files to write. The desktop app
saves one with Ctrl S, the CLI runs it with `sigmaray run`, and agents send them to the MCP server
or the HTTP API. TOML and JSON are interchangeable; `sigmaray schema recipe` prints the JSON Schema.

```toml
version = 1
name = "brick"                      # {name} in output paths

[settings]
seed = 0                            # for ops that use randomness
bit_depth = "16"                    # default for outputs without their own

[inputs]
color = "brick_color.jpg"           # relative to the recipe file
normal_detail = { path = "detail_n.png", kind = "normal" }

[[nodes]]
id = "height"
op = "height.from_color"
inputs = { image = "color" }
params = { fine = 0.8, ai_model = "depth-anything-v2-small" }

[[nodes]]
id = "normal"
op = "normal.from_height@1"         # optionally pinned to a version
inputs = { height = "height" }
params = { strength = 2.0, format = "directx" }

[[nodes]]
id = "detailed"
op = "normal.blend"
inputs = { base = "normal", detail = "normal_detail" }

[[outputs]]
from = "detailed.normal"            # node.port, or just the node for its first output
path = "out/{name}_normal.png"

[[outputs]]
from = "height"
path = "out/{name}_height.exr"
bit_depth = "32"
```

## Inputs

An input is a file path, or a table with `path`, `kind` (how to read an image, e.g. `normal` keeps
it non-colour) or an inline `value`. Images and meshes are both inputs; meshes go to `bake.mesh`
ports. On the command line, `--input color=other.jpg` replaces an input for one run, and
`sigmaray batch` replaces one for every file in a folder.

## Nodes

`op` is an op id (`sigmaray ops list`). `inputs` maps the op's input ports to a source: a recipe
input name, a node id (its first output) or `node.port`. `params` holds only the params you
change; the rest use the op's defaults (`sigmaray ops describe <op>`). Unknown params are
errors, so typos fail loudly. `enabled = false` skips a node, and `position = [x, y]` is where the
desktop graph editor draws it.

## Outputs

`path` supports `{name}`, `{node}`, `{port}` and `{ext}`; the extension picks the file format.
Relative paths are resolved against `-o/--output-dir`, or the recipe's folder without it. Set
`optional = true` for outputs an op may not produce (for example vertex colours when the mesh has
none).

## Running

The engine runs independent nodes in parallel, and caches every node by the hash of its op,
params and inputs, so re-running a recipe after changing one param only recomputes what depends
on it. `--dry-run` validates the graph and prints the execution plan without running anything.

```sh
sigmaray run brick.sigma.toml -o build/ --overwrite --json
sigmaray run brick.sigma.toml --set normal.strength=3 --input color=moss.jpg
sigmaray batch brick.sigma.toml textures/ -o build/
```

## Editing as a graph

The desktop **Graph** workspace edits any recipe visually: it opens files with Ctrl O, shows a live
preview of every node, and saves positions back into the recipe. See
[Desktop app](desktop.md#graph).
