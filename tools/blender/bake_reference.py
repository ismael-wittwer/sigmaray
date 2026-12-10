"""Generate the baker reference fixtures with Blender (Cycles).

Writes the low- and high-poly meshes as OBJ and a tangent-space normal map baked by Blender,
which `crates/sigmaray-bake/tests/reference.rs` compares against Sigmaray's baker.

    blender -b --factory-startup --python tools/blender/bake_reference.py -- crates/sigmaray-bake/tests/fixtures

Re-run it only when the fixture geometry changes; the outputs are committed.
"""

import math
import os
import sys

import bpy

OUT = os.path.abspath(sys.argv[sys.argv.index("--") + 1] if "--" in sys.argv else "fixtures")
GRID = 96
SIZE = 256
EXTRUSION = 0.2


def height(x, y):
    z = 0.0
    for cx, cy, r, h in [(0.0, 0.0, 0.25, 0.1), (-0.3, 0.3, 0.1, 0.05), (0.3, -0.3, 0.12, -0.04)]:
        r2 = ((x - cx) ** 2 + (y - cy) ** 2) / (r * r)
        if r2 < 1.0:
            z += h * (1.0 - r2) ** 2
    return z + 0.006 * math.sin((x + 0.5) * 24.0) * math.sin((y + 0.5) * 24.0)


def high_mesh():
    verts = []
    for j in range(GRID + 1):
        for i in range(GRID + 1):
            x, y = i / GRID - 0.5, j / GRID - 0.5
            verts.append((x, y, height(x, y)))
    faces = []
    for j in range(GRID):
        for i in range(GRID):
            a = j * (GRID + 1) + i
            b, c = a + 1, a + GRID + 1
            faces += [(a, b, c + 1), (a, c + 1, c)]
    return verts, faces


LOW_VERTS = [(-0.5, -0.5, 0.0), (0.5, -0.5, 0.0), (0.5, 0.5, 0.0), (-0.5, 0.5, 0.0)]
LOW_UVS = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
LOW_FACES = [(0, 1, 2), (0, 2, 3)]


def write_obj(path, verts, faces, uvs=None):
    with open(path, "w", newline="\n") as f:
        f.write("# Sigmaray baker reference fixture (tools/blender/bake_reference.py)\n")
        for v in verts:
            f.write("v {:.6f} {:.6f} {:.6f}\n".format(*v))
        if uvs:
            for t in uvs:
                f.write("vt {:.6f} {:.6f}\n".format(*t))
        for face in faces:
            if uvs:
                f.write("f " + " ".join(f"{i + 1}/{i + 1}" for i in face) + "\n")
            else:
                f.write("f " + " ".join(str(i + 1) for i in face) + "\n")


def object_from(name, verts, faces, uvs=None):
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(verts, [], faces)
    if uvs:
        layer = mesh.uv_layers.new(name="UVMap")
        for poly in mesh.polygons:
            for li in poly.loop_indices:
                layer.data[li].uv = uvs[mesh.loops[li].vertex_index]
    for poly in mesh.polygons:
        poly.use_smooth = True
    mesh.update()
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def main():
    os.makedirs(OUT, exist_ok=True)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    hv, hf = high_mesh()
    write_obj(os.path.join(OUT, "reference_high.obj"), hv, hf)
    write_obj(os.path.join(OUT, "reference_low.obj"), LOW_VERTS, LOW_FACES, LOW_UVS)

    high = object_from("high", hv, hf)
    low = object_from("low", LOW_VERTS, LOW_FACES, LOW_UVS)

    image = bpy.data.images.new("reference_normal", SIZE, SIZE, float_buffer=True)
    image.colorspace_settings.name = "Non-Color"
    mat = bpy.data.materials.new("bake")
    mat.use_nodes = True
    node = mat.node_tree.nodes.new("ShaderNodeTexImage")
    node.image = image
    mat.node_tree.nodes.active = node
    low.data.materials.append(mat)

    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 16
    bake = scene.render.bake
    bake.use_selected_to_active = True
    bake.cage_extrusion = EXTRUSION
    bake.max_ray_distance = 0.0
    bake.margin = 8
    bake.normal_space = "TANGENT"
    bake.normal_r, bake.normal_g, bake.normal_b = "POS_X", "POS_Y", "POS_Z"

    for o in scene.objects:
        o.select_set(False)
    high.select_set(True)
    low.select_set(True)
    bpy.context.view_layer.objects.active = low
    bpy.ops.object.bake(type="NORMAL")

    image.filepath_raw = os.path.join(OUT, "reference_normal_blender.png")
    image.file_format = "PNG"
    image.save()
    print(f"wrote fixtures to {OUT} with Blender {bpy.app.version_string}")


main()
