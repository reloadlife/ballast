"""
Procedural Blender 4.x studio scene generator for Ballast's hero 3D sculpture.

Generates the machined aluminum spindle, three beveled Chart-Under-Glass platter
tiers (Applications, Your Files, and Ballast/Caches), frosted glass orbital
telemetry halo, and a 3-point Cycles softbox studio lighting rig.

Usage:
    blender --background --python website/scripts/blender/generate_sculpture.py -- \
        --export-glb website/public/ballast-sculpture.glb \
        --render website/public/sculpture-blender.png
"""

import argparse
import math
import sys

try:
    import bpy  # type: ignore
except ImportError:
    print("Run this script inside Blender: blender --background --python generate_sculpture.py")
    sys.exit(1)


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def make_pbr_material(name, rgba, metallic=0.2, roughness=0.22, coat=0.9, transmission=0.0):
    mat = bpy.data.materials.new(name=name)
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes.get("Principled BSDF")
    bsdf.inputs["Base Color"].default_value = rgba
    bsdf.inputs["Metallic"].default_value = metallic
    bsdf.inputs["Roughness"].default_value = roughness
    if "Coat Weight" in bsdf.inputs:
        bsdf.inputs["Coat Weight"].default_value = coat
        bsdf.inputs["Coat Roughness"].default_value = 0.12
    if "Transmission Weight" in bsdf.inputs and transmission > 0:
        bsdf.inputs["Transmission Weight"].default_value = transmission
        bsdf.inputs["IOR"].default_value = 1.46
    return mat


def create_arc_slice(name, inner_r, outer_r, start_angle, end_angle, depth, z_pos, material, segments=48):
    mesh = bpy.data.meshes.new(name)
    verts = []
    faces = []
    step = (end_angle - start_angle) / segments

    for i in range(segments + 1):
        a = start_angle + i * step
        c, s = math.cos(a), math.sin(a)
        verts.append((c * outer_r, s * outer_r, 0.0))
        verts.append((c * inner_r, s * inner_r, 0.0))
        verts.append((c * outer_r, s * outer_r, depth))
        verts.append((c * inner_r, s * inner_r, depth))

    for i in range(segments):
        b = i * 4
        n = (i + 1) * 4
        faces.append((b, n, n + 1, b + 1))          # bottom
        faces.append((b + 2, b + 3, n + 3, n + 2))  # top
        faces.append((b, b + 2, n + 2, n))          # outer
        faces.append((b + 1, n + 1, n + 3, b + 3))  # inner

    # End caps
    last = segments * 4
    faces.append((0, 1, 3, 2))
    faces.append((last, last + 2, last + 3, last + 1))

    mesh.from_pydata(verts, [], faces)
    mesh.update()
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.collection.objects.link(obj)
    obj.location.z = z_pos
    obj.data.materials.append(material)

    bevel = obj.modifiers.new(name="Bevel", type="BEVEL")
    bevel.width = 0.055
    bevel.segments = 4
    for poly in obj.data.polygons:
        poly.use_smooth = True
    return obj


def build_sculpture(open_amount=0.0):
    root = bpy.data.objects.new("BallastSculpture", None)
    bpy.context.collection.objects.link(root)

    aluminum = make_pbr_material("AnodizedAluminum", (0.85, 0.88, 0.91, 1.0), metallic=0.85, roughness=0.22, coat=0.5)
    apps_mat = make_pbr_material("DepthApps", (0.08, 0.23, 0.33, 1.0), metallic=0.28, roughness=0.20, coat=0.95)
    files_mat = make_pbr_material("DepthFiles", (0.23, 0.52, 0.67, 1.0), metallic=0.18, roughness=0.22, coat=0.9)
    ballast_mat = make_pbr_material("BallastCoral", (0.94, 0.39, 0.19, 1.0), metallic=0.16, roughness=0.18, coat=1.0)
    glass_mat = make_pbr_material("TelemetryGlass", (0.84, 0.94, 0.98, 1.0), metallic=0.0, roughness=0.10, coat=1.0, transmission=0.82)

    # Spindle core
    bpy.ops.mesh.primitive_cylinder_add(vertices=64, radius=0.68, depth=1.55, location=(0, 0, 0))
    spindle = bpy.context.active_object
    spindle.name = "SpindleCore"
    spindle.data.materials.append(aluminum)
    spindle.parent = root

    slices = [
        ("Apps", 0.41, apps_mat, False),
        ("Files", 0.34, files_mat, False),
        ("Ballast", 0.25, ballast_mat, True),
    ]

    for layer in range(3):
        start = layer * 0.14
        outer_r = 2.08 - layer * 0.04
        for label, frac, mat, is_ballast in slices:
            end = start + frac * math.tau
            gap = 0.032
            mid = (start + end) / 2
            z = (layer - 1) * (0.48 + open_amount * 0.34) - 0.14
            obj = create_arc_slice(
                f"Tier{layer}_{label}",
                inner_r=0.94,
                outer_r=outer_r,
                start_angle=start + gap,
                end_angle=end - gap,
                depth=0.28,
                z_pos=z + (open_amount * 0.34 if is_ballast else 0.0),
                material=mat,
            )
            if is_ballast and open_amount > 0:
                obj.location.x = math.cos(mid) * open_amount * 0.88
                obj.location.y = math.sin(mid) * open_amount * 0.88
            obj.parent = root
            start = end

    # Frosted glass telemetry halo
    bpy.ops.mesh.primitive_torus_add(
        major_radius=2.68, minor_radius=0.085, major_segments=96, minor_segments=32, location=(0, 0, 0)
    )
    halo = bpy.context.active_object
    halo.name = "TelemetryHalo"
    halo.rotation_euler.x = 0.28
    halo.data.materials.append(glass_mat)
    halo.parent = root

    root.rotation_euler = (-0.68, -0.36, -0.24)
    return root


def setup_studio():
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 96
    scene.render.film_transparent = True
    scene.render.resolution_x = 1812
    scene.render.resolution_y = 1350

    bpy.ops.object.camera_add(location=(0, -11.4, 0.3), rotation=(math.radians(88.5), 0, 0))
    cam = bpy.context.active_object
    cam.data.lens = 58
    scene.camera = cam

    lights = [
        ("KeySoftbox", (-4.5, -8.5, 7.2), 650, (1.0, 0.99, 0.98), 4.0),
        ("WarmFill", (6.0, -4.5, -2.5), 260, (1.0, 0.81, 0.70), 5.0),
        ("SeaRim", (1.5, 6.5, 4.5), 420, (0.56, 0.79, 0.90), 3.5),
    ]
    for name, loc, energy, color, size in lights:
        bpy.ops.object.light_add(type="AREA", location=loc)
        light = bpy.context.active_object
        light.name = name
        light.data.energy = energy
        light.data.color = color
        light.data.size = size


def main():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    parser = argparse.ArgumentParser()
    parser.add_argument("--open", type=float, default=0.0)
    parser.add_argument("--export-glb", type=str, default="")
    parser.add_argument("--render", type=str, default="")
    args = parser.parse_args(argv)

    clear_scene()
    build_sculpture(open_amount=args.open)
    setup_studio()

    if args.export_glb:
        bpy.ops.export_scene.gltf(filepath=args.export_glb, export_format="GLB", export_apply=True)
    if args.render:
        bpy.context.scene.render.filepath = args.render
        bpy.ops.render.render(write_still=True)


if __name__ == "__main__":
    main()
