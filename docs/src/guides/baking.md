# Baking high-poly detail onto a low-poly mesh

```sh
sigmaray bake --low low.fbx --high high.obj --maps normal,ao,curvature,height --res 4096 -o out/
```

`bake` is the alias of the `bake.mesh` op. Meshes can be OBJ, glTF/GLB, PLY or FBX. The low-poly
mesh needs UVs; the high-poly mesh does not.

## Maps

| Map | Port | Notes |
|---|---|---|
| Tangent-space normal | `normal` | MikkTSpace, so it matches Blender, Unreal, Unity and Godot. `--normal-format directx` flips green. |
| Object-space normal | `object_normal` | |
| Ambient occlusion | `ao` | `--ao-rays`, `--ao-distance`, `--ao-ground` for a floor occluder. |
| Bent normal | `bent_normal` | Average unoccluded direction, tangent space. |
| Curvature | `curvature` | 0.5 is flat, brighter is convex. `--curvature-strength`. |
| Thickness | `thickness` | Rays cast into the mesh; white is thin. |
| Position | `position` | Normalised to the high-poly bounding box. |
| Height | `height` | 0.5 is the low-poly surface; see the displacement scale below. |
| Material ID | `material_id` | Colours from `--set id_colors={"rock":"#808080"}` or stable automatic ones. |
| Vertex colour | `vertex_color` | |
| Mask | `mask` | UV coverage, antialiased. |
| Ray miss | `ray_miss` | White where no ray hit the high-poly mesh: increase the distances or use a cage. |

## Ray distances and cages

Rays start `front_distance` above the low-poly surface and continue `back_distance` below it. Both
are fractions of the mesh size (default 0.02) unless `--absolute-distances` makes them mesh units.
Detail that sticks out further than the front distance is missed and shows up in `ray_miss`.

For hard-surface models a cage gives exact control: pass a copy of the low-poly mesh with the
vertices pushed outward (`--cage cage.obj`). It must have the same vertex and triangle count.

## The report

Every bake returns a `report` value (in `--json` output under `values["op.report"]`):

- `backend`: `gpu` or `cpu`
- `coverage`: share of texels inside UV islands
- `ray_miss`: share of covered texels whose rays missed
- `height_range`: largest height deviation in mesh units
- `displacement`: `{ midlevel: 0.5, scale }`, ready for Blender's Displacement node or a material's displacement scale
- `warnings`: high miss ratios, UVs outside 0..1, and maps the high-poly mesh has no data for (vertex colours, materials)

Agents should check `ray_miss` and `warnings` and re-run with larger distances when misses are high.

## Quality and speed

`--supersample` takes 1, 4, 9 or 16 samples per texel (default 4). Secondary rays (AO, bent normals
and thickness) run once per texel. With a GPU, a 2048² bake of normal, AO, curvature, height and bent
normal maps against about 500k triangles takes a few seconds. Preview runs (`--preview`, and the desktop
app's live view) cap the resolution at 512 and use fewer rays.
